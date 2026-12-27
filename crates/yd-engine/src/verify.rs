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
use yd_core::{FileStatus, HashAlgo};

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

/// Инкрементальный хэш (SHA-256 или MD5): обновляется прямо во время записи
/// чанков, поэтому файл не приходится перечитывать целиком после скачивания.
pub enum Hasher {
    Sha256(Sha256),
    Md5(Md5),
}

impl Hasher {
    pub fn new(algo: HashAlgo) -> Self {
        match algo {
            HashAlgo::Sha256 => Hasher::Sha256(Sha256::new()),
            HashAlgo::Md5 => Hasher::Md5(Md5::new()),
        }
    }

    pub fn update(&mut self, data: &[u8]) {
        match self {
            Hasher::Sha256(h) => h.update(data),
            Hasher::Md5(h) => h.update(data),
        }
    }

    pub fn finalize_hex(self) -> String {
        match self {
            Hasher::Sha256(h) => hex::encode(h.finalize()),
            Hasher::Md5(h) => hex::encode(h.finalize()),
        }
    }
}

/// Потоковый хэш файла (SHA-256 или MD5), hex в нижнем регистре.
pub fn hash_file(path: &Path, algo: HashAlgo) -> io::Result<String> {
    let mut f = File::open(path)?;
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
) -> io::Result<Option<bool>> {
    if let Some(expected) = sha256 {
        let actual = hash_file(path, HashAlgo::Sha256)?;
        return Ok(Some(actual.eq_ignore_ascii_case(expected.trim())));
    }
    if let Some(expected) = md5 {
        let actual = hash_file(path, HashAlgo::Md5)?;
        return Ok(Some(actual.eq_ignore_ascii_case(expected.trim())));
    }
    Ok(None)
}

/// Вердикт по одному файлу verify-only: `Ok(())` — файл на месте и хэш сошёлся
/// (либо хэша в метаданных нет), `Err(причина)` — проблема.
pub async fn verify_one(rt: &Arc<TaskRuntime>, slot: &FileSlot) -> Result<(), String> {
    let target = rt.task.dest_dir.join(&slot.local_rel);
    if !target.exists() {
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
            verify_entry(&p, Some("irrelevant"), Some(good)).unwrap(),
            Some(true)
        );
        assert_eq!(verify_entry(&p, Some("irrelevant"), Some(bad)).unwrap(), Some(false));
        assert_eq!(
            verify_entry(&p, Some("5d41402abc4b2a76b9719d911017c592"), None).unwrap(),
            Some(true)
        );
        assert_eq!(verify_entry(&p, None, None).unwrap(), None);
    }

    #[test]
    fn hasher_incremental_matches_file_hash() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("big.bin");
        let data: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(&p, &data).unwrap();
        for algo in [HashAlgo::Md5, HashAlgo::Sha256] {
            let mut h = Hasher::new(algo);
            for chunk in data.chunks(70_000) {
                h.update(chunk);
            }
            assert_eq!(h.finalize_hex(), hash_file(&p, algo).unwrap());
        }
    }
}
