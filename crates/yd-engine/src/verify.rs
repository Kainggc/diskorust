//! Проверка хэшей файлов и имена `.part`-файлов.

use md5::Md5;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use yd_core::HashAlgo;

/// Путь частично скачанного файла: `<имя>.part` рядом с целевым.
pub fn part_path(target: &Path) -> PathBuf {
    let mut name = target
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    name.push(".part");
    target.with_file_name(name)
}

/// Потоковый хэш файла (SHA-256 или MD5), hex в нижнем регистре.
pub fn hash_file(path: &Path, algo: HashAlgo) -> io::Result<String> {
    let mut f = File::open(path)?;
    let mut buf = vec![0u8; 1024 * 1024];
    match algo {
        HashAlgo::Sha256 => {
            let mut h = Sha256::new();
            loop {
                let n = f.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                h.update(&buf[..n]);
            }
            Ok(hex::encode(h.finalize()))
        }
        HashAlgo::Md5 => {
            let mut h = Md5::new();
            loop {
                let n = f.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                h.update(&buf[..n]);
            }
            Ok(hex::encode(h.finalize()))
        }
    }
}

/// Проверить файл по ожидаемым хэшам: SHA-256 предпочтительно, MD5 как fallback.
///
/// `Ok(None)` — хэшей нет, проверять нечего.
pub fn verify_entry(path: &Path, md5: Option<&str>, sha256: Option<&str>) -> io::Result<Option<bool>> {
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
        assert_eq!(verify_entry(&p, Some("irrelevant"), Some(good)).unwrap(), Some(true));
        assert_eq!(verify_entry(&p, Some("irrelevant"), Some(bad)).unwrap(), Some(false));
        assert_eq!(
            verify_entry(&p, Some("5d41402abc4b2a76b9719d911017c592"), None).unwrap(),
            Some(true)
        );
        assert_eq!(verify_entry(&p, None, None).unwrap(), None);
    }
}
