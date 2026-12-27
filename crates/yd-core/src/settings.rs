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
        }
    }
}
