//! Файл обнаружения контрольного API (`control.json`) и его тип.

use serde::{Deserialize, Serialize};
use std::path::Path;
use uuid::Uuid;
use yd_core::fs_path;

/// Версия контрольного API.
pub const API_VERSION: u32 = 1;

/// Что пишет GUI-процесс при старте: порт loopback-сервера и токен.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ControlInfo {
    pub api_version: u32,
    pub port: u16,
    pub token: String,
    pub pid: u32,
}

impl ControlInfo {
    pub fn new(port: u16, pid: u32) -> Self {
        Self {
            api_version: API_VERSION,
            port,
            token: generate_token(),
            pid,
        }
    }
}

/// Случайный токен (128 бит) для Bearer-заголовка.
pub fn generate_token() -> String {
    format!(
        "{}{}",
        Uuid::new_v4().simple(),
        Uuid::new_v4().simple()
    )
}

pub fn write_control_info(path: &Path, info: &ControlInfo) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(fs_path(parent))?;
    }
    let json = serde_json::to_vec_pretty(info)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    std::fs::write(fs_path(path), json)?;
    // В control.json лежит Bearer-токен локального API — доступ только владельцу.
    crate::file_acl::restrict_to_owner(path);
    Ok(())
}

pub fn read_control_info(path: &Path) -> Option<ControlInfo> {
    let bytes = std::fs::read(fs_path(path)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub fn remove_control_info(path: &Path) {
    let _ = std::fs::remove_file(fs_path(path));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_info_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("control.json");
        let info = ControlInfo::new(12345, 42);
        write_control_info(&path, &info).unwrap();
        let got = read_control_info(&path).unwrap();
        assert_eq!(got.port, 12345);
        assert_eq!(got.pid, 42);
        assert_eq!(got.api_version, API_VERSION);
        assert!(got.token.len() >= 32);
        remove_control_info(&path);
        assert!(read_control_info(&path).is_none());
    }
}
