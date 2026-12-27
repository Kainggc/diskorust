//! Загрузка по публичной ссылке: типы запросов и константы.
//!
//! Алгоритм (реализация — этапы 3–4):
//! 1. `public_key = extract_public_key(url)`;
//! 2. рекурсивный обход `public_meta` (пагинация `limit`/`offset`) → список файлов;
//! 3. воркеры (Semaphore на `concurrency`, default 16) берут файлы из очереди;
//! 4. на каждый файл: свежий `public_download_href` → GET с `Range: bytes=<.part len>-`
//!    → пишем в `<файл>.part` → verify хэша → rename;
//! 5. ретраи с backoff на 429/5xx/сеть, `Retry-After` учитывается;
//! 6. пауза — отмена in-flight запросов через `CancellationToken`, `.part` остаётся.

use std::path::PathBuf;
use yd_core::TaskOptions;

/// Число элементов на страницу при обходе публичной папки.
pub const PAGE_LIMIT: u32 = 1000;

/// Запрос на скачивание публичной ссылки.
#[derive(Clone, Debug)]
pub struct DownloadRequest {
    pub url: String,
    pub public_key: String,
    pub dest_dir: PathBuf,
    pub options: TaskOptions,
}

/// Запись о файле, полученная обходом публичного ресурса (до сохранения в Store).
#[derive(Clone, Debug)]
pub struct RemoteFile {
    /// Путь внутри публичного ресурса (`/dir/f.bin`).
    pub remote_path: String,
    /// Относительный локальный путь (`root/dir/f.bin` или `dir/f.bin`).
    pub local_rel: PathBuf,
    pub size: u64,
    pub md5: Option<String>,
    pub sha256: Option<String>,
}
