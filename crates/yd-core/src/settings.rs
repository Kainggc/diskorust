use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Расположение файлов приложения.
///
/// **Портативно по умолчанию:** `state.db`, `control.json`, `logs\` лежат в
/// папке с программой (рядом с `yadirust.exe`). Переопределяется переменной
/// окружения `YADIRUST_DATA_DIR`.
#[derive(Clone, Debug)]
pub struct AppPaths {
    pub data_dir: PathBuf,
}

impl AppPaths {
    /// Папка с исполняемым файлом (где лежит программа).
    fn exe_dir() -> Option<PathBuf> {
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf))
    }

    /// Старый каталог данных (до портативного режима) — для одноразового переноса.
    pub fn legacy_dir() -> Option<PathBuf> {
        let base = directories::BaseDirs::new()?;
        let dir = base.data_dir().join("YaDiskRust");
        if dir.is_dir() { Some(dir) } else { None }
    }

    /// Пути по умолчанию: портативно — папка с программой
    /// (либо `YADIRUST_DATA_DIR`, если задана).
    pub fn resolve() -> Self {
        if let Ok(dir) = std::env::var("YADIRUST_DATA_DIR") {
            let dir = dir.trim();
            if !dir.is_empty() {
                return Self {
                    data_dir: PathBuf::from(dir),
                };
            }
        }
        let dir = Self::exe_dir()
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."));
        Self { data_dir: dir }
    }

    /// Явные пути (для тестов и нестандартного размещения).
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
        self.migrate_legacy();
        std::fs::create_dir_all(&self.data_dir)?;
        std::fs::create_dir_all(self.logs_dir())?;
        Ok(())
    }

    /// Одноразовый перенос данных из старого `%APPDATA%\YaDiskRust`, если в
    /// папке с программой ещё нет `state.db` (лучшее старание, ошибки не
    /// считаются фатальными). `control.json` не переносится — он от старого
    /// запущенного процесса.
    pub fn migrate_legacy(&self) {
        let Some(old) = Self::legacy_dir() else { return };
        if old == self.data_dir || self.db_path().exists() {
            return;
        }
        let _ = std::fs::create_dir_all(&self.data_dir);
        for name in ["state.db"] {
            let src = old.join(name);
            if src.is_file() {
                let dst = self.data_dir.join(name);
                if !dst.exists() {
                    if std::fs::rename(&src, &dst).is_err() {
                        if std::fs::copy(&src, &dst).is_ok() {
                            let _ = std::fs::remove_file(&src);
                        }
                    }
                }
            }
        }
        let old_logs = old.join("logs");
        if old_logs.is_dir() {
            let new_logs = self.logs_dir();
            let _ = std::fs::create_dir_all(&new_logs);
            if let Ok(rd) = std::fs::read_dir(&old_logs) {
                for e in rd.flatten() {
                    let dst = new_logs.join(e.file_name());
                    if !dst.exists() {
                        let _ = std::fs::rename(e.path(), &dst);
                    }
                }
            }
        }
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
    /// Папка скачивания по умолчанию; `None` — «Загрузки\yadirust».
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
    /// «Загрузки\yadirust» в профиле пользователя.
    pub fn default_download_dir(&self) -> PathBuf {
        if let Some(d) = &self.default_dest_dir {
            return d.clone();
        }
        directories::UserDirs::new()
            .and_then(|u| u.download_dir().map(|d| d.join("yadirust")))
            .unwrap_or_else(|| {
                std::env::current_dir()
                    .unwrap_or_default()
                    .join("yadirust")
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
        assert!(s.default_download_dir().ends_with("yadirust"));
    }
}
