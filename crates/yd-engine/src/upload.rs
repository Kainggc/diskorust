//! Выгрузка файлов и папок на свой Яндекс.Диск.
//!
//! Алгоритм (этап 10):
//! 1. обход локальных путей: папки → `create_folder` (`PUT /v1/disk/resources`);
//! 2. на каждый файл: `upload_href(path, overwrite)` → `PUT href` телом файла;
//! 3. параллельность — N файлов одновременно; прогресс — по отправленным байтам;
//! 4. ретраи на 429/5xx/сеть (свежий href на каждую попытку — живёт 30 минут).

use std::path::PathBuf;

/// Запрос на выгрузку на Диск.
#[derive(Clone, Debug)]
pub struct UploadRequest {
    /// Локальные файлы/папки.
    pub paths: Vec<PathBuf>,
    /// Папка на Диске, куда грузим (например `/backups/2026`).
    pub dest_dir: String,
    pub overwrite: bool,
    pub concurrency: usize,
}
