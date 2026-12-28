//! Проверка хэшей: потоковый `Hasher`, хэш файла, имена `.part`,
//! и verify-only воркер (пересчёт хэшей без сети).

use md5::Md5;
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use yd_core::{FileStatus, HashAlgo, fs_path};

use crate::engine::{Engine, FileSlot, TaskRuntime};

/// Путь частично скачанного файла: `<имя>.part` рядом с целевым.
pub fn part_path(target: &Path) -> PathBuf {
    let mut name = target
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    name.push(".part");
    target.with_file_name(name)
}

/// Инкрементальный хэш (SHA-256, MD5 или «mrCloud» Облака Mail.ru):
/// обновляется прямо во время записи чанков, поэтому файл не приходится
/// перечитывать целиком после скачивания.
pub enum Hasher {
    Sha256(Sha256),
    Md5(Md5),
    /// Хэш «mrCloud»: `SHA1("mrCloud" + данные + десятичный_размер)` в верхнем
    /// регистре; для файлов < 21 байта — содержимое, дополненное нулями до
    /// 20 байт, в hex (без SHA1). Формула проверена на живом файле Mail.ru.
    MrCloud {
        sha: sha1::Sha1,
        size: u64,
        head: [u8; 20],
    },
}

impl Hasher {
    pub fn new(algo: HashAlgo) -> Self {
        match algo {
            HashAlgo::Sha256 => Hasher::Sha256(Sha256::new()),
            HashAlgo::Md5 => Hasher::Md5(Md5::new()),
            HashAlgo::MrCloud => {
                use sha1::Digest as _;
                let mut sha = sha1::Sha1::new();
                sha.update(b"mrCloud");
                Hasher::MrCloud {
                    sha,
                    size: 0,
                    head: [0u8; 20],
                }
            }
        }
    }

    pub fn update(&mut self, data: &[u8]) {
        match self {
            Hasher::Sha256(h) => h.update(data),
            Hasher::Md5(h) => h.update(data),
            Hasher::MrCloud { sha, size, head } => {
                use sha1::Digest as _;
                sha.update(data);
                let filled = (*size).min(20) as usize;
                if filled < 20 {
                    let take = (20 - filled).min(data.len());
                    head[filled..filled + take].copy_from_slice(&data[..take]);
                }
                *size += data.len() as u64;
            }
        }
    }

    pub fn finalize_hex(self) -> String {
        match self {
            Hasher::Sha256(h) => hex::encode(h.finalize()),
            Hasher::Md5(h) => hex::encode(h.finalize()),
            Hasher::MrCloud {
                mut sha,
                size,
                head,
            } => {
                if size < 21 {
                    return hex::encode(head).to_uppercase();
                }
                use sha1::Digest as _;
                sha.update(size.to_string().as_bytes());
                hex::encode(sha.finalize()).to_uppercase()
            }
        }
    }
}

/// Потоковый хэш файла (SHA-256 или MD5), hex в нижнем регистре.
pub fn hash_file(path: &Path, algo: HashAlgo) -> io::Result<String> {
    let mut f = File::open(fs_path(path))?;
    let mut h = Hasher::new(algo);
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize_hex())
}

/// Проверить файл по ожидаемым хэшам: SHA-256 предпочтительно, MD5 как fallback.
///
/// `Ok(None)` — хэшей нет, проверять нечего.
pub fn verify_entry(
    path: &Path,
    md5: Option<&str>,
    sha256: Option<&str>,
    mrcloud: Option<&str>,
) -> io::Result<Option<bool>> {
    if let Some(expected) = sha256 {
        let actual = hash_file(path, HashAlgo::Sha256)?;
        return Ok(Some(actual.eq_ignore_ascii_case(expected.trim())));
    }
    if let Some(expected) = md5 {
        let actual = hash_file(path, HashAlgo::Md5)?;
        return Ok(Some(actual.eq_ignore_ascii_case(expected.trim())));
    }
    if let Some(expected) = mrcloud {
        let actual = hash_file(path, HashAlgo::MrCloud)?;
        return Ok(Some(actual.eq_ignore_ascii_case(expected.trim())));
    }
    Ok(None)
}

/// Вердикт по одному файлу verify-only: `Ok(())` — файл на месте и хэш сошёлся
/// (либо хэша в метаданных нет), `Err(причина)` — проблема.
pub async fn verify_one(rt: &Arc<TaskRuntime>, slot: &FileSlot) -> Result<(), String> {
    let target = rt.task.dest_dir.join(&slot.local_rel);
    if std::fs::metadata(fs_path(&target)).is_err() {
        return Err("файл отсутствует".to_string());
    }
    let Some((algo, expected)) = slot.best_hash() else {
        return Ok(());
    };
    let expected = expected.to_string();
    let path = target.clone();
    match tokio::task::spawn_blocking(move || hash_file(&path, algo)).await {
        Ok(Ok(actual)) => {
            if actual.eq_ignore_ascii_case(&expected) {
                Ok(())
            } else {
                Err(format!(
                    "хэш не совпал: ожидался {expected}, получен {actual}"
                ))
            }
        }
        Ok(Err(e)) => Err(format!("ошибка чтения: {e}")),
        Err(e) => Err(format!("внутренняя ошибка: {e}")),
    }
}

/// Воркер verify-only: берёт индексы из общей очереди и пересчитывает хэши.
pub async fn verify_worker(
    _engine: Arc<Engine>,
    rt: Arc<TaskRuntime>,
    slots: Arc<Vec<FileSlot>>,
    queue: Arc<Mutex<VecDeque<u32>>>,
) {
    loop {
        if rt.cancel.is_cancelled() {
            break;
        }
        let idx = {
            let mut q = queue.lock().unwrap_or_else(|e| e.into_inner());
            q.pop_front()
        };
        let Some(idx) = idx else { break };
        let Some(slot) = slots.get(idx as usize) else {
            continue;
        };
        slot.set_status(FileStatus::Verifying);
        rt.begin_file(idx);

        let verdict = verify_one(&rt, slot).await;

        match verdict {
            Ok(()) => {
                slot.set_error(None);
                slot.set_status(FileStatus::Done);
            }
            Err(msg) => {
                slot.set_error(Some(msg));
                slot.set_status(FileStatus::Failed);
            }
        }
        rt.done_files.fetch_add(1, Ordering::Relaxed);
        rt.end_file(idx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn part_path_appends_suffix() {
        let p = part_path(Path::new("C:/out/dir/video.mp4"));
        assert_eq!(p, PathBuf::from("C:/out/dir/video.mp4.part"));
    }

    #[test]
    fn md5_of_hello() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("hello.txt");
        std::fs::write(&p, b"hello").unwrap();
        assert_eq!(
            hash_file(&p, HashAlgo::Md5).unwrap(),
            "5d41402abc4b2a76b9719d911017c592"
        );
    }

    #[test]
    fn sha256_of_hello() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("hello.txt");
        std::fs::write(&p, b"hello").unwrap();
        assert_eq!(
            hash_file(&p, HashAlgo::Sha256).unwrap(),
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        );
    }

    #[test]
    fn sha256_preferred_and_mismatch_detected() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("hello.txt");
        std::fs::write(&p, b"hello").unwrap();
        let good = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";
        let bad = "0000000000000000000000000000000000000000000000000000000000000000";
        assert_eq!(
            verify_entry(&p, Some("irrelevant"), Some(good), None).unwrap(),
            Some(true)
        );
        assert_eq!(
            verify_entry(&p, Some("irrelevant"), Some(bad), None).unwrap(),
            Some(false)
        );
        assert_eq!(
            verify_entry(&p, Some("5d41402abc4b2a76b9719d911017c592"), None, None).unwrap(),
            Some(true)
        );
        assert_eq!(verify_entry(&p, None, None, None).unwrap(), None);
    }

    #[test]
    fn hasher_incremental_matches_file_hash() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("big.bin");
        let data: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(&p, &data).unwrap();
        for algo in [HashAlgo::Md5, HashAlgo::Sha256, HashAlgo::MrCloud] {
            let mut h = Hasher::new(algo);
            for chunk in data.chunks(70_000) {
                h.update(chunk);
            }
            assert_eq!(h.finalize_hex(), hash_file(&p, algo).unwrap());
        }
    }

    #[test]
    fn mrcloud_hash_known_vectors() {
        // Маленький файл (< 21 байта): содержимое + нули до 20 байт, hex (верхний регистр).
        let dir = tempfile::tempdir().unwrap();
        let small = dir.path().join("hello.txt");
        std::fs::write(&small, b"hello").unwrap();
        assert_eq!(
            hash_file(&small, HashAlgo::MrCloud).unwrap(),
            "68656C6C6F000000000000000000000000000000"
        );
        // 21 байт: SHA1("mrCloud" + данные + "21") — эталон посчитан независимо.
        let big = dir.path().join("vec21.bin");
        let data: Vec<u8> = (0..21u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(&big, &data).unwrap();
        assert_eq!(
            hash_file(&big, HashAlgo::MrCloud).unwrap(),
            "F76ACEA396FBD1097F8A679965399D11A2210F98"
        );
        // Инкрементально (кусками по 7 байт) — тот же результат.
        let mut h = Hasher::new(HashAlgo::MrCloud);
        for ch in data.chunks(7) {
            h.update(ch);
        }
        assert_eq!(h.finalize_hex(), "F76ACEA396FBD1097F8A679965399D11A2210F98");
        assert_eq!(
            verify_entry(
                &big,
                None,
                None,
                Some("f76acea396fbd1097f8a679965399d11a2210f98")
            )
            .unwrap(),
            Some(true)
        );
    }
}
