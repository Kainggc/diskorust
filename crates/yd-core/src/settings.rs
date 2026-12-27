use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Расположение файлов приложения.
///
/// `%APPDATA%\YaDiskRust\` (Windows) — `state.db`, `control.json`, `logs\`.
#[derive(Clone, Debug)]
pub struct AppPaths {
    pub data_dir: PathBuf,
}

impl AppPaths {
    /// Пути по умолчанию в профиле текущего пользователя.
    pub fn resolve() -> Self {
        let base = directories::BaseDirs::new()
            .map(|b| b.data_dir().to_path_buf())
            .unwrap_or_else(|| PathBuf::from("."));
        Self {
            data_dir: base.join("YaDiskRust"),
        }
    }

    /// Явные пути (для тестов и переносимого режима).
    pub fn with_data_dir(dir: impl Into<PathBuf>) -> Self {
        Self {
            data_dir: dir.into(),
        }
    }

    pub fn db_path(&self) -> PathBuf {
        self.data_dir.join("state.db")
    }

    pub fn control_json(&self) -> PathBuf {
        self.data_dir.join("control.json")
    }

    pub fn logs_dir(&self) -> PathBuf {
        self.data_dir.join("logs")
    }

    pub fn ensure_dirs(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.data_dir)?;
        std::fs::create_dir_all(self.logs_dir())?;
        Ok(())
    }

    pub fn db_path_for(root: &Path) -> PathBuf {
        root.join("state.db")
    }
}

/// Глобальные настройки (хранятся в таблице `settings`).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct AppSettings {
    /// Одновременных загрузок файлов по умолчанию.
    pub concurrency: usize,
    /// Проверять хэши после скачивания.
    pub verify_after_download: bool,
    /// Оставлять `.part` после отмены задачи.
    pub keep_part_on_cancel: bool,
    /// Сохранять корневую папку публичной ссылки.
    pub preserve_root_folder: bool,
    /// Перезаписывать файлы на Диске при выгрузке.
    pub overwrite_uploads: bool,
    /// Папка скачивания по умолчанию; `None` — «Загрузки\YaDiskRust».
    #[serde(default)]
    pub default_dest_dir: Option<PathBuf>,
}

pub const DEFAULT_CONCURRENCY: usize = 16;

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            concurrency: DEFAULT_CONCURRENCY,
            verify_after_download: true,
            keep_part_on_cancel: true,
            preserve_root_folder: true,
            overwrite_uploads: false,
            default_dest_dir: None,
        }
    }
}

impl AppSettings {
    /// Действующая папка скачивания по умолчанию: явно заданная или
    /// «Загрузки\YaDiskRust» в профиле пользователя.
    pub fn default_download_dir(&self) -> PathBuf {
        if let Some(d) = &self.default_dest_dir {
            return d.clone();
        }
        directories::UserDirs::new()
            .and_then(|u| u.download_dir().map(|d| d.join("YaDiskRust")))
            .unwrap_or_else(|| {
                std::env::current_dir()
                    .unwrap_or_default()
                    .join("YaDiskRust")
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_default_dir_wins_over_user_downloads() {
        let mut s = AppSettings::default();
        s.default_dest_dir = Some(PathBuf::from("D:/Загрузки"));
        assert_eq!(s.default_download_dir(), PathBuf::from("D:/Загрузки"));
        s.default_dest_dir = None;
        assert!(s.default_download_dir().ends_with("YaDiskRust"));
    }
}
