//! Загрузка по публичной ссылке: рекурсивный обход, пул воркеров,
//! Range-докачка из `.part`, инкрементальный хэш, ретраи.

use crate::engine::{Engine, EngineConfig, FileSlot, TaskRuntime};
use crate::verify::{Hasher, part_path};
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use std::collections::{HashSet, VecDeque};
use std::future::Future;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use tokio_util::sync::CancellationToken;
use yd_api::{ApiError, MailRuMeta, PublicSource, detect_public_link};
use yd_core::{
    FileStatus, HashAlgo, MAX_LOCAL_NAME_UNITS, TaskOptions, TaskSource, fs_path, local_name_len,
    path_key, truncate_local_name, truncate_local_units,
};

/// Число элементов на страницу при обходе публичной папки.
pub const PAGE_LIMIT: u32 = 1000;

/// Размер буфера записи на диск (накапливаем чанки перед write_all).
const WRITE_BUFFER_BYTES: usize = 512 * 1024;

/// Запрос на скачивание публичной ссылки.
#[derive(Clone, Debug)]
pub struct DownloadRequest {
    pub url: String,
    pub public_key: String,
    pub dest_dir: PathBuf,
    pub options: TaskOptions,
}

/// Запись о файле, полученная обходом публичного ресурса (до сохранения в Store).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RemoteFile {
    /// Путь внутри публичного ресурса (`/dir/f.bin`); `/` — файл, отданный
    /// публичной ссылкой напрямую (для него `path` в API не передаётся).
    pub remote_path: String,
    /// Относительный локальный путь (`root/dir/f.bin` или `dir/f.bin`).
    pub local_rel: PathBuf,
    pub size: u64,
    pub md5: Option<String>,
    pub sha256: Option<String>,
    /// Хэш «mrCloud» Облака Mail.ru.
    pub mrcloud_hash: Option<String>,
}

/// Папка, которую ещё предстоит обойти (элемент очереди чекпоинта обхода).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ScanFolder {
    /// `None` — корень публичной ссылки Яндекса; `Some(путь)` — папка Яндекса
    /// (`/dir`) или weblink Облака Mail.ru.
    pub remote: Option<String>,
    /// Локальный префикс пути (санитизированные имена папок).
    pub prefix: PathBuf,
    /// Смещение следующей страницы внутри этой папки.
    #[serde(default)]
    pub offset: u32,
    /// Токен следующей страницы Google Диска (`nextPageToken`); у Яндекса и
    /// Mail.ru не используется.
    #[serde(default)]
    pub page_token: Option<String>,
}

/// Состояние обхода публичной ссылки. Сохраняется в `state.db` как чекпоинт,
/// чтобы после сбоя/паузы/перезапуска продолжить обход с сохранённой папки и
/// смещения, а не начинать с нуля.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ScanState {
    /// Имя корня ссылки (для названия задачи).
    pub root_title: Option<String>,
    /// Санитизированное имя корня (префикс при `preserve_root_folder`).
    pub root_name: String,
    /// Очередь папок к обходу (BFS); у первой — текущее смещение.
    pub pending: VecDeque<ScanFolder>,
    /// Уже найденные файлы.
    pub files: Vec<RemoteFile>,
}

impl ScanState {
    fn totals(&self) -> (usize, u64) {
        (self.files.len(), self.files.iter().map(|f| f.size).sum())
    }

    fn seen(&self) -> HashSet<String> {
        self.files.iter().map(|f| path_key(&f.local_rel)).collect()
    }
}

/// Результат обхода публичной ссылки.
pub enum ScanResult {
    /// Обход завершён: `root_name` — имя корня публичной ссылки (для названия
    /// задачи), `files` — список файлов.
    Done {
        root_name: Option<String>,
        files: Vec<RemoteFile>,
    },
    Canceled,
}

/// Имя файла/папки, безопасное для Windows (без `<>:"/\|?*`, `..`, хвостовых
/// точек/пробелов и зарезервированных имён).
pub fn sanitize_name(raw: &str) -> String {
    // Без встроенной обрезки sanitize-filename: она режет по 255 БАЙТАМ и
    // отрезает расширение; длину считаем сами в единицах UTF-16 (лимит NTFS).
    let s = sanitize_filename::sanitize_with_options(
        raw,
        sanitize_filename::Options {
            windows: cfg!(windows),
            truncate: false,
            replacement: "",
        },
    );
    let s = s.trim().trim_end_matches(['.', ' ']).trim_start();
    let s = if s.is_empty() || s == "." || s == ".." {
        "unnamed".to_string()
    } else {
        s.to_string()
    };
    // Компонент имени не длиннее 250 единиц (UTF-16 на Windows / байт UTF-8 на
    // macOS/Unix): иначе имя + ".part" не помещается в лимит 255 и файл не скачается.
    truncate_local_name(&s, MAX_LOCAL_NAME_UNITS)
}

/// Параметр `path` для API: для одиночного публичного файла (`/`) не передаём.
pub fn path_param(remote_path: &str) -> Option<&str> {
    if remote_path == "/" || remote_path.is_empty() {
        None
    } else {
        Some(remote_path)
    }
}

/// Интервал периодического сохранения чекпоинта обхода (секунды).
const CHECKPOINT_INTERVAL: Duration = Duration::from_secs(10);

/// Максимальная задержка повтора по `Retry-After` (секунды): защита от
/// «подождите сутки» в заголовке сервера.
pub(crate) const MAX_RETRY_AFTER_SECS: u64 = 300;

/// Сон с отменой по токену: `true` — отменили (пауза/удаление задачи).
pub(crate) async fn sleep_cancel_token(cancel: &CancellationToken, d: Duration) -> bool {
    tokio::select! {
        _ = cancel.cancelled() => true,
        _ = tokio::time::sleep(d) => false,
    }
}

/// Итог повторяемого запроса листинга.
enum RetryResult<T> {
    Ok(T),
    Canceled,
    Failed(ApiError),
}

/// Выполнить запрос листинга с ретраями: повторяются сетевые сбои, 429 и 5xx;
/// задержка — из `Retry-After` (не более 300 с) либо экспоненциальный backoff.
/// Всего попыток — `cfg.retries` (включая первую).
async fn retry_listing<'a, T, F>(
    cfg: &EngineConfig,
    cancel: &CancellationToken,
    mut call: F,
) -> RetryResult<T>
where
    F: FnMut() -> Pin<Box<dyn Future<Output = Result<T, ApiError>> + Send + 'a>>,
{
    let max_attempts = cfg.retries.max(1);
    let mut failures: u32 = 0;
    loop {
        if cancel.is_cancelled() {
            return RetryResult::Canceled;
        }
        match call().await {
            Ok(v) => return RetryResult::Ok(v),
            Err(e) => {
                failures += 1;
                if !e.is_retryable() || failures >= max_attempts {
                    return RetryResult::Failed(e);
                }
                let delay = match e.retry_after() {
                    Some(secs) => Duration::from_secs(secs.min(MAX_RETRY_AFTER_SECS)),
                    None => backoff(cfg, failures),
                };
                if sleep_cancel_token(cancel, delay).await {
                    return RetryResult::Canceled;
                }
            }
        }
    }
}

/// Сохранить чекпоинт обхода в `state.db` (запись — в blocking-пуле).
async fn save_scan_checkpoint(engine: &Arc<Engine>, task_id: &str, state: &ScanState) {
    let Ok(bytes) = serde_json::to_vec(state) else {
        return;
    };
    let store = engine.store.clone();
    let id = task_id.to_string();
    match tokio::task::spawn_blocking(move || store.set_scan_checkpoint(&id, &bytes)).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => tracing::warn!("не удалось сохранить чекпоинт обхода: {e}"),
        Err(e) => tracing::warn!("не удалось сохранить чекпоинт обхода: {e}"),
    }
}

/// Рекурсивный обход публичной ссылки Яндекса (BFS по папкам, пагинация по
/// `offset`). Каждая страница листинга повторяется при сетевых сбоях/429/5xx
/// (backoff + `Retry-After`), а состояние обхода сохраняется чекпоинтом —
/// после сбоя/паузы обход продолжается с сохранённой папки и смещения.
///
/// Имена санитизируются; дубли путей не допускаются (счётчик для совпадений).
pub async fn scan_public(
    engine: &Arc<Engine>,
    public_key: &str,
    preserve_root: bool,
    task_id: &str,
    checkpoint: Option<ScanState>,
    cancel: &CancellationToken,
    mut on_progress: impl FnMut(usize, u64),
) -> Result<ScanResult, ApiError> {
    let cfg = &engine.config;
    let api = &engine.api;

    let mut state = match checkpoint {
        Some(cp) => cp,
        None => {
            let root = match retry_listing(cfg, cancel, || {
                Box::pin(api.public_meta(public_key, None, 1, 0))
            })
            .await
            {
                RetryResult::Ok(r) => r,
                RetryResult::Canceled => return Ok(ScanResult::Canceled),
                RetryResult::Failed(e) => return Err(e),
            };
            let root_title = root
                .name
                .clone()
                .map(|n| n.trim().to_string())
                .filter(|n| !n.is_empty());
            let root_name = sanitize_name(root.name.as_deref().unwrap_or("download"));

            if root.is_file() {
                return Ok(ScanResult::Done {
                    root_name: root_title,
                    files: vec![RemoteFile {
                        remote_path: "/".to_string(),
                        local_rel: PathBuf::from(&root_name),
                        size: root.size.unwrap_or(0),
                        md5: root.md5.clone(),
                        sha256: root.sha256.clone(),
                        mrcloud_hash: None,
                    }],
                });
            }

            let base_prefix = if preserve_root {
                PathBuf::from(&root_name)
            } else {
                PathBuf::new()
            };
            let mut pending = VecDeque::new();
            pending.push_back(ScanFolder {
                remote: None,
                prefix: base_prefix,
                offset: 0,
                page_token: None,
            });
            ScanState {
                root_title,
                root_name,
                pending,
                files: Vec::new(),
            }
        }
    };

    let mut seen: HashSet<String> = state.seen();
    let mut last_save = Instant::now();
    while let Some(front) = state.pending.front().cloned() {
        if cancel.is_cancelled() {
            save_scan_checkpoint(engine, task_id, &state).await;
            return Ok(ScanResult::Canceled);
        }
        let page = match retry_listing(cfg, cancel, || {
            Box::pin(api.public_meta(
                public_key,
                front.remote.as_deref(),
                PAGE_LIMIT,
                front.offset,
            ))
        })
        .await
        {
            RetryResult::Ok(p) => p,
            RetryResult::Canceled => {
                save_scan_checkpoint(engine, task_id, &state).await;
                return Ok(ScanResult::Canceled);
            }
            RetryResult::Failed(e) => {
                save_scan_checkpoint(engine, task_id, &state).await;
                return Err(e);
            }
        };
        let Some(list) = page.embedded else {
            state.pending.pop_front();
            continue;
        };
        if list.items.is_empty() {
            state.pending.pop_front();
            continue;
        }
        for item in &list.items {
            let name = sanitize_name(item.name.as_deref().unwrap_or("unnamed"));
            if item.is_dir() {
                let child_remote = item.path.clone().unwrap_or_default();
                state.pending.push_back(ScanFolder {
                    remote: Some(child_remote),
                    prefix: front.prefix.join(name),
                    offset: 0,
                    page_token: None,
                });
            } else if item.is_file() {
                let remote = item.path.clone().unwrap_or_default();
                let size = item.size.unwrap_or(0);
                // Уникальное имя с учётом коллизий после санитизации и
                // регистронезависимого сравнения (File.mp4 == file.mp4 на NTFS).
                let local_rel = unique_local(&front.prefix, &name, &mut seen);
                state.files.push(RemoteFile {
                    remote_path: remote,
                    local_rel,
                    size,
                    md5: item.md5.clone(),
                    sha256: item.sha256.clone(),
                    mrcloud_hash: None,
                });
            }
        }
        let new_offset = front.offset + list.items.len() as u32;
        if list.total > 0 && new_offset >= list.total {
            state.pending.pop_front();
        } else if let Some(cur) = state.pending.front_mut() {
            cur.offset = new_offset;
        }
        let (total_files, total_bytes) = state.totals();
        on_progress(total_files, total_bytes);
        if last_save.elapsed() >= CHECKPOINT_INTERVAL {
            save_scan_checkpoint(engine, task_id, &state).await;
            last_save = Instant::now();
        }
    }

    Ok(ScanResult::Done {
        root_name: state.root_title,
        files: state.files,
    })
}

/// Уникальный локальный путь: если имя уже занято (после санитизации или
/// совпадения), добавляет « (1)», « (2)»…
pub(crate) fn unique_local(prefix: &Path, name: &str, seen: &mut HashSet<String>) -> PathBuf {
    let mut local_rel = prefix.join(name);
    let mut n = 1u32;
    while !seen.insert(path_key(&local_rel)) {
        let stem = local_rel
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("file")
            .to_string();
        let ext = local_rel
            .extension()
            .and_then(|s| s.to_str())
            .map(|e| format!(".{e}"))
            .unwrap_or_default();
        let suffix = format!(" ({n})");
        let ext_units = local_name_len(&ext);
        let suffix_units = local_name_len(&suffix);
        // Суффикс « (n)» и расширение должны помещаться в лимит имени файла.
        let max_stem = MAX_LOCAL_NAME_UNITS
            .saturating_sub(ext_units + suffix_units)
            .max(1);
        let mut stem_cut = truncate_local_units(&stem, max_stem);
        let trimmed = stem_cut.trim_end_matches(['.', ' ']).trim_end().len();
        stem_cut.truncate(trimmed);
        if stem_cut.is_empty() {
            stem_cut = truncate_local_units("file", max_stem);
        }
        let parent = local_rel
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_default();
        let candidate = format!("{stem_cut}{suffix}{ext}");
        let candidate = if local_name_len(&candidate) > MAX_LOCAL_NAME_UNITS {
            truncate_local_name(&candidate, MAX_LOCAL_NAME_UNITS)
        } else {
            candidate
        };
        local_rel = parent.join(candidate);
        n += 1;
    }
    local_rel
}

/// Полный weblink элемента листинга Mail.ru (у файлов/папок он иерархический:
/// `<корень>/<путь>/<имя>`). Некоторые ответы отдают weblink без имени —
/// дописываем, как в известных скриптах сообщества.
fn mailru_child_weblink(parent: &str, item: &MailRuMeta) -> String {
    let mut wl = item
        .weblink
        .clone()
        .filter(|w| !w.is_empty())
        .unwrap_or_else(|| format!("{parent}/{}", item.name));
    if !wl.ends_with(&format!("/{}", item.name)) {
        wl = format!("{wl}/{}", item.name);
    }
    wl
}

/// Рекурсивный обход публичной ссылки Облака Mail.ru (BFS по папкам).
/// Листинг повторяется при сетевых сбоях/429/5xx (backoff + `Retry-After`),
/// состояние обхода сохраняется чекпоинтом.
///
/// У файлов `remote_path` — полный weblink (по нему потом берётся ссылка на
/// скачивание), `mrcloud_hash` — хэш из листинга (для проверки целостности).
pub async fn scan_mailru(
    engine: &Arc<Engine>,
    weblink: &str,
    preserve_root: bool,
    task_id: &str,
    checkpoint: Option<ScanState>,
    cancel: &CancellationToken,
    mut on_progress: impl FnMut(usize, u64),
) -> Result<ScanResult, ApiError> {
    let cfg = &engine.config;
    let client = &engine.mailru;

    let mut state = match checkpoint {
        Some(cp) => cp,
        None => {
            let root = match retry_listing(cfg, cancel, || Box::pin(client.meta(weblink))).await {
                RetryResult::Ok(r) => r,
                RetryResult::Canceled => return Ok(ScanResult::Canceled),
                RetryResult::Failed(e) => return Err(e),
            };
            let root_name = sanitize_name(if root.name.is_empty() {
                "download"
            } else {
                &root.name
            });
            let root_title = {
                let n = root.name.trim().to_string();
                if n.is_empty() { None } else { Some(n) }
            };

            if root.is_file() {
                return Ok(ScanResult::Done {
                    root_name: root_title,
                    files: vec![RemoteFile {
                        remote_path: weblink.to_string(),
                        local_rel: PathBuf::from(&root_name),
                        size: root.size.unwrap_or(0),
                        md5: None,
                        sha256: None,
                        mrcloud_hash: root.hash.clone(),
                    }],
                });
            }
            if !root.is_dir() {
                return Err(ApiError::Decode(format!(
                    "неизвестный тип объекта Облака Mail.ru: {:?}",
                    root.kind
                )));
            }

            let base_prefix = if preserve_root {
                PathBuf::from(&root_name)
            } else {
                PathBuf::new()
            };
            let mut pending = VecDeque::new();
            pending.push_back(ScanFolder {
                remote: Some(weblink.to_string()),
                prefix: base_prefix,
                offset: 0,
                page_token: None,
            });
            ScanState {
                root_title,
                root_name,
                pending,
                files: Vec::new(),
            }
        }
    };

    let mut seen: HashSet<String> = state.seen();
    let mut last_save = Instant::now();
    while let Some(front) = state.pending.front().cloned() {
        if cancel.is_cancelled() {
            save_scan_checkpoint(engine, task_id, &state).await;
            return Ok(ScanResult::Canceled);
        }
        let folder_wl = front.remote.clone().unwrap_or_default();
        let page = match retry_listing(cfg, cancel, || {
            Box::pin(client.list_folder(&folder_wl, front.offset, PAGE_LIMIT))
        })
        .await
        {
            RetryResult::Ok(p) => p,
            RetryResult::Canceled => {
                save_scan_checkpoint(engine, task_id, &state).await;
                return Ok(ScanResult::Canceled);
            }
            RetryResult::Failed(e) => {
                save_scan_checkpoint(engine, task_id, &state).await;
                return Err(e);
            }
        };
        if page.items.is_empty() {
            state.pending.pop_front();
            continue;
        }
        for item in &page.items {
            let name = sanitize_name(if item.name.is_empty() {
                "unnamed"
            } else {
                &item.name
            });
            let child_wl = mailru_child_weblink(&folder_wl, item);
            if item.is_dir() {
                state.pending.push_back(ScanFolder {
                    remote: Some(child_wl),
                    prefix: front.prefix.join(&name),
                    offset: 0,
                    page_token: None,
                });
            } else if item.is_file() {
                let size = item.size.unwrap_or(0);
                let local_rel = unique_local(&front.prefix, &name, &mut seen);
                state.files.push(RemoteFile {
                    remote_path: child_wl,
                    local_rel,
                    size,
                    md5: None,
                    sha256: None,
                    mrcloud_hash: item.hash.clone(),
                });
            }
        }
        let new_offset = front.offset + page.items.len() as u32;
        if page.total > 0 && new_offset >= page.total {
            state.pending.pop_front();
        } else if let Some(cur) = state.pending.front_mut() {
            cur.offset = new_offset;
        }
        let (total_files, total_bytes) = state.totals();
        on_progress(total_files, total_bytes);
        if last_save.elapsed() >= CHECKPOINT_INTERVAL {
            save_scan_checkpoint(engine, task_id, &state).await;
            last_save = Instant::now();
        }
    }

    Ok(ScanResult::Done {
        root_name: state.root_title,
        files: state.files,
    })
}

fn google_not_supported(message: &str) -> ApiError {
    ApiError::Google {
        status: 400,
        reason: "not_supported".into(),
        message: message.to_string(),
        retry_after: None,
    }
}

/// Рекурсивный обход публичной ссылки Google Диска (файл или папка) через
/// Drive API v3 с API-ключом пользователя. Папки обходятся BFS с
/// `nextPageToken`, состояние сохраняется чекпоинтом. Документы Google
/// (Docs/Таблицы/Презентации) и ярлыки пропускаются — `alt=media` для них
/// недоступен. У файлов `remote_path` — Google ID (по нему идёт скачивание и
/// проверка MD5).
pub async fn scan_google(
    engine: &Arc<Engine>,
    file_id: &str,
    preserve_root: bool,
    task_id: &str,
    checkpoint: Option<ScanState>,
    cancel: &CancellationToken,
    mut on_progress: impl FnMut(usize, u64),
) -> Result<ScanResult, ApiError> {
    let cfg = &engine.config;
    let client = &engine.google;

    let mut state = match checkpoint {
        Some(cp) => cp,
        None => {
            let root = match retry_listing(cfg, cancel, || Box::pin(client.meta(file_id))).await {
                RetryResult::Ok(r) => r,
                RetryResult::Canceled => return Ok(ScanResult::Canceled),
                RetryResult::Failed(e) => return Err(e),
            };
            if root.is_shortcut() {
                return Err(google_not_supported(
                    "ярлыки Google Диска не скачиваются — откройте исходный файл по его ссылке",
                ));
            }
            if root.trashed == Some(true) {
                return Err(google_not_supported(
                    "файл или папка находятся в корзине Google Диска — восстановите их или откройте другую ссылку",
                ));
            }
            if root.is_native_google_doc() {
                return Err(google_not_supported(
                    "документы Google (Документы, Таблицы, Презентации) не скачиваются — поддерживаются только обычные файлы и папки",
                ));
            }
            let root_name = sanitize_name(root.display_name());
            let root_title = {
                let n = root.name.trim().to_string();
                if n.is_empty() { None } else { Some(n) }
            };

            if !root.is_folder() {
                let id = if root.id.trim().is_empty() {
                    file_id.to_string()
                } else {
                    root.id.clone()
                };
                return Ok(ScanResult::Done {
                    root_name: root_title,
                    files: vec![RemoteFile {
                        remote_path: id,
                        local_rel: PathBuf::from(&root_name),
                        size: root.size_bytes(),
                        md5: root.md5_checksum.clone(),
                        sha256: None,
                        mrcloud_hash: None,
                    }],
                });
            }

            let base_prefix = if preserve_root {
                PathBuf::from(&root_name)
            } else {
                PathBuf::new()
            };
            let folder_id = if root.id.trim().is_empty() {
                file_id.to_string()
            } else {
                root.id.clone()
            };
            let mut pending = VecDeque::new();
            pending.push_back(ScanFolder {
                remote: Some(folder_id),
                prefix: base_prefix,
                offset: 0,
                page_token: None,
            });
            ScanState {
                root_title,
                root_name,
                pending,
                files: Vec::new(),
            }
        }
    };

    let mut seen: HashSet<String> = state.seen();
    let mut last_save = Instant::now();
    while let Some(front) = state.pending.front().cloned() {
        if cancel.is_cancelled() {
            save_scan_checkpoint(engine, task_id, &state).await;
            return Ok(ScanResult::Canceled);
        }
        let folder_id = front.remote.clone().unwrap_or_default();
        let page = match retry_listing(cfg, cancel, || {
            Box::pin(client.list_folder(&folder_id, front.page_token.as_deref(), PAGE_LIMIT))
        })
        .await
        {
            RetryResult::Ok(p) => p,
            RetryResult::Canceled => {
                save_scan_checkpoint(engine, task_id, &state).await;
                return Ok(ScanResult::Canceled);
            }
            RetryResult::Failed(e) => {
                save_scan_checkpoint(engine, task_id, &state).await;
                return Err(e);
            }
        };
        for item in &page.files {
            if item.trashed == Some(true) {
                continue;
            }
            let name = sanitize_name(item.display_name());
            if item.is_folder() {
                if item.id.trim().is_empty() {
                    continue;
                }
                state.pending.push_back(ScanFolder {
                    remote: Some(item.id.clone()),
                    prefix: front.prefix.join(&name),
                    offset: 0,
                    page_token: None,
                });
            } else if item.is_shortcut() || item.is_native_google_doc() {
                // Ярлыки и родные документы Google не скачиваются.
                continue;
            } else if !item.id.trim().is_empty() {
                let local_rel = unique_local(&front.prefix, &name, &mut seen);
                state.files.push(RemoteFile {
                    remote_path: item.id.clone(),
                    local_rel,
                    size: item.size_bytes(),
                    md5: item.md5_checksum.clone(),
                    sha256: None,
                    mrcloud_hash: None,
                });
            }
        }
        if let Some(token) = page.next_page_token.filter(|t| !t.trim().is_empty()) {
            if let Some(cur) = state.pending.front_mut() {
                // У Google ID папки хранится в remote; offset не нужен.
                cur.remote = Some(folder_id);
                cur.page_token = Some(token);
            }
        } else {
            state.pending.pop_front();
        }
        let (total_files, total_bytes) = state.totals();
        on_progress(total_files, total_bytes);
        if last_save.elapsed() >= CHECKPOINT_INTERVAL {
            save_scan_checkpoint(engine, task_id, &state).await;
            last_save = Instant::now();
        }
    }

    Ok(ScanResult::Done {
        root_name: state.root_title,
        files: state.files,
    })
}

/// Итог по одному файлу.
pub enum FileOutcome {
    Done,
    Failed(String),
    Stopped,
    /// Файл отмечен «не скачивать» (Skipped) — воркер берёт следующий.
    Skipped,
}

/// Цикл воркера: забирает индексы файлов из общей очереди и качает их.
pub async fn worker_loop(
    engine: Arc<Engine>,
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

        // Блокировка локального пути (две задачи в одну папку не пишут один
        // `.part`), затем общее разрешение на передачу файла (лимит всех задач).
        let target = rt.task.dest_dir.join(&slot.local_rel);
        let path_lock = engine.path_lock(&target);
        let _guard = tokio::select! {
            g = path_lock.lock() => g,
            _ = rt.cancel.cancelled() => break,
        };
        if rt.cancel.is_cancelled() {
            break;
        }
        let Some(_transfer) = engine.acquire_transfer(&rt.cancel).await else {
            break;
        };

        match download_one(&engine, &rt, slot).await {
            FileOutcome::Done => {
                slot.set_error(None);
                slot.set_status(FileStatus::Done);
                rt.done_files.fetch_add(1, Ordering::Relaxed);
                rt.end_file(idx);
            }
            FileOutcome::Failed(msg) => {
                slot.set_error(Some(msg));
                slot.set_status(FileStatus::Failed);
                rt.end_file(idx);
            }
            FileOutcome::Stopped => {
                rt.end_file(idx);
                break;
            }
            FileOutcome::Skipped => {
                rt.end_file(idx);
            }
        }
    }
}

enum StreamEnd {
    Eof,
    Error(String),
    Stopped,
    /// Файл отмечен Skipped во время потока.
    Skipped,
}

pub(crate) fn backoff(cfg: &EngineConfig, attempt: u32) -> Duration {
    let exp = attempt.saturating_sub(1).min(10);
    let mult = 1u32 << exp;
    cfg.retry_base_delay
        .saturating_mul(mult)
        .min(cfg.retry_max_delay)
}

/// `Retry-After` ответа с ограничением сверху: даже если сервер просит
/// «жди сутки», ждём не дольше `MAX_RETRY_AFTER_SECS`.
fn capped_retry_after(secs: u64) -> Duration {
    Duration::from_secs(secs.min(MAX_RETRY_AFTER_SECS))
}

fn retry_after(resp: &reqwest::Response) -> Option<Duration> {
    resp.headers()
        .get(reqwest::header::RETRY_AFTER)?
        .to_str()
        .ok()?
        .trim()
        .parse::<u64>()
        .ok()
        .map(capped_retry_after)
}

/// Сон с отменой: `true` — отменили (пауза/отмена задачи).
pub(crate) async fn sleep_cancel(rt: &TaskRuntime, d: Duration) -> bool {
    sleep_cancel_token(&rt.cancel, d).await
}

async fn prehash_part(part: &Path, offset: u64, algo: HashAlgo) -> std::io::Result<Hasher> {
    let part = part.to_path_buf();
    tokio::task::spawn_blocking(move || -> std::io::Result<Hasher> {
        let mut f = std::fs::File::open(fs_path(&part))?;
        let mut h = Hasher::new(algo);
        let mut buf = vec![0u8; 1 << 20];
        let mut left = offset;
        while left > 0 {
            let want = left.min(buf.len() as u64) as usize;
            let n = f.read(&mut buf[..want])?;
            if n == 0 {
                break;
            }
            h.update(&buf[..n]);
            left -= n as u64;
        }
        Ok(h)
    })
    .await
    .map_err(|e| std::io::Error::other(e.to_string()))?
}

fn reset_file_progress(
    rt: &TaskRuntime,
    slot: &FileSlot,
    offset: &mut u64,
    hasher: &mut Option<Hasher>,
    algo: Option<HashAlgo>,
) {
    if *offset > 0 {
        crate::engine::add_task_bytes(rt, -(*offset as i64));
    }
    *offset = 0;
    slot.bytes_done.store(0, Ordering::Relaxed);
    *hasher = algo.map(Hasher::new);
}

/// После обрыва/ошибки записи приводим счётчики и хэш к фактическому `.part`.
async fn resync_after_error(
    part: &Path,
    rt: &TaskRuntime,
    slot: &FileSlot,
    offset: &mut u64,
    hasher: &mut Option<Hasher>,
    algo: Option<HashAlgo>,
) -> Result<(), String> {
    let real = tokio::fs::metadata(fs_path(part))
        .await
        .map(|m| m.len())
        .unwrap_or(0);
    let counted = *offset;
    if counted != real {
        if counted > real {
            crate::engine::add_task_bytes(rt, -((counted - real) as i64));
        } else {
            crate::engine::add_task_bytes(rt, (real - counted) as i64);
        }
        slot.bytes_done.store(real, Ordering::Relaxed);
        *offset = real;
        *hasher = match algo {
            Some(a) if real > 0 => Some(
                prehash_part(part, real, a)
                    .await
                    .map_err(|e| e.to_string())?,
            ),
            Some(a) => Some(Hasher::new(a)),
            None => None,
        };
    }
    Ok(())
}

/// Разобрать `Content-Range` ответа 206: `bytes start-end/total` (`total`
/// может быть `*`). Проверяет порядок границ; некорректная строка → `None`.
pub(crate) fn parse_content_range(value: &str) -> Option<(u64, Option<u64>)> {
    let (unit, rest) = value.trim().split_once(' ')?;
    if !unit.eq_ignore_ascii_case("bytes") {
        return None;
    }
    let (range, total) = rest.split_once('/')?;
    let (start, end) = range.split_once('-')?;
    let start: u64 = start.trim().parse().ok()?;
    let end: u64 = end.trim().parse().ok()?;
    if end < start {
        return None;
    }
    let total = match total.trim() {
        "*" => None,
        t => Some(t.parse::<u64>().ok()?),
    };
    if let Some(t) = total
        && (t == 0 || end >= t)
    {
        return None;
    }
    Some((start, total))
}

/// Проверить `Content-Range` у ответа 206 до записи в `.part`: начало
/// диапазона должно совпадать с текущим смещением, а общий размер (если
/// известен) — с размером файла. Иначе докачка повредила бы файл.
fn check_partial_content(
    resp: &reqwest::Response,
    offset: u64,
    expected_size: u64,
) -> Result<(), String> {
    let raw = resp
        .headers()
        .get(reqwest::header::CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| "сервер вернул 206 без заголовка Content-Range".to_string())?;
    let (start, total) = parse_content_range(raw)
        .ok_or_else(|| format!("сервер вернул некорректный Content-Range: {raw}"))?;
    if start != offset {
        return Err(format!(
            "сервер начал диапазон с байта {start}, ожидался {offset} (Content-Range: {raw})"
        ));
    }
    if let Some(t) = total
        && expected_size > 0
        && t != expected_size
    {
        return Err(format!(
            "сервер сообщил общий размер {t}, ожидался {expected_size} (Content-Range: {raw})"
        ));
    }
    if expected_size > 0 && total.is_none() {
        return Err(format!(
            "сервер не указал общий размер файла (Content-Range: {raw})"
        ));
    }
    Ok(())
}

/// Сбросить содержимое готового `.part` на диск до переименования: на Windows
/// `FlushFileBuffers`, на Unix `fsync` (`sync_all`).
async fn sync_file_before_rename(part: &Path) -> Result<(), String> {
    let part = part.to_path_buf();
    let res = tokio::task::spawn_blocking(move || -> std::io::Result<()> {
        let f = std::fs::OpenOptions::new()
            .write(true)
            .open(fs_path(&part))?;
        f.sync_all()
    })
    .await
    .map_err(|e| e.to_string())
    .and_then(|r| r.map_err(|e| e.to_string()));
    res.map_err(|e| format!("не удалось сбросить .part на диск: {e}"))
}

/// Потоково пишем тело ответа в `.part`, попутно обновляя хэш и счётчики.
#[allow(clippy::too_many_arguments)]
async fn stream_body(
    engine: &Arc<Engine>,
    resp: reqwest::Response,
    part: &Path,
    truncate: bool,
    offset: &mut u64,
    rt: &Arc<TaskRuntime>,
    slot: &FileSlot,
    hasher: &mut Option<Hasher>,
) -> StreamEnd {
    let mut opts = tokio::fs::OpenOptions::new();
    opts.create(true).write(true);
    if truncate {
        opts.truncate(true);
    } else {
        opts.append(true);
    }
    let mut file = match opts.open(fs_path(part)).await {
        Ok(f) => f,
        Err(e) => return StreamEnd::Error(format!("не удалось открыть .part: {e}")),
    };

    let mut stream = resp.bytes_stream();
    let mut buf: Vec<u8> = Vec::with_capacity(WRITE_BUFFER_BYTES);

    loop {
        tokio::select! {
            _ = rt.cancel.cancelled() => {
                if !buf.is_empty() {
                    let _ = file.write_all(&buf).await;
                    buf.clear();
                }
                let _ = file.flush().await;
                return StreamEnd::Stopped;
            }
            chunk = stream.next() => match chunk {
                None => {
                    if !buf.is_empty()
                        && let Err(e) = file.write_all(&buf).await {
                            return StreamEnd::Error(e.to_string());
                        }
                    let _ = file.flush().await;
                    return StreamEnd::Eof;
                }
                Some(Ok(bytes)) => {
                    if slot.status() == FileStatus::Skipped {
                        let _ = file.flush().await;
                        return StreamEnd::Skipped;
                    }
                    let n = bytes.len() as u64;
                    if !engine.throttle(n, &rt.cancel).await {
                        if !buf.is_empty() {
                            let _ = file.write_all(&buf).await;
                        }
                        let _ = file.flush().await;
                        return StreamEnd::Stopped;
                    }
                    if let Some(h) = hasher.as_mut() {
                        h.update(&bytes);
                    }
                    *offset += n;
                    slot.bytes_done.fetch_add(n, Ordering::Relaxed);
                    crate::engine::add_task_bytes(rt, n as i64);
                    crate::engine::add_task_active_bytes(rt, n);
                    buf.extend_from_slice(&bytes);
                    if buf.len() >= WRITE_BUFFER_BYTES {
                        if let Err(e) = file.write_all(&buf).await {
                            return StreamEnd::Error(e.to_string());
                        }
                        buf.clear();
                    }
                }
                Some(Err(e)) => {
                    if !buf.is_empty() {
                        let _ = file.write_all(&buf).await;
                        buf.clear();
                    }
                    let _ = file.flush().await;
                    return StreamEnd::Error(e.to_string());
                }
            }
        }
    }
}

/// Скачать один файл с докачкой, ретраями и проверкой хэша.
async fn download_one(engine: &Arc<Engine>, rt: &Arc<TaskRuntime>, slot: &FileSlot) -> FileOutcome {
    if slot.status() == FileStatus::Skipped {
        return FileOutcome::Skipped;
    }
    let cfg = &engine.config;
    let opts = &rt.task.options;
    // Провайдер определяем по исходной ссылке задачи.
    let source = match &rt.task.source {
        TaskSource::PublicLink { url, public_key } => match detect_public_link(url) {
            Ok(s) => s,
            // Старые задачи / ключ без ссылки — считаем ссылкой Яндекса.
            Err(_) => PublicSource::Yandex {
                key: public_key.clone(),
            },
        },
        _ => return FileOutcome::Failed("задача не является публичной ссылкой".into()),
    };

    let target = rt.task.dest_dir.join(&slot.local_rel);
    let part = part_path(&target);
    if let Some(parent) = target.parent()
        && let Err(e) = tokio::fs::create_dir_all(fs_path(parent)).await
    {
        return FileOutcome::Failed(format!(
            "не удалось создать папку {}: {e}",
            parent.display()
        ));
    }

    let want_verify = opts.verify;
    let algo = if want_verify {
        slot.best_hash().map(|(a, _)| a)
    } else {
        None
    };
    let expected: Option<String> = if want_verify {
        slot.best_hash().map(|(_, h)| h.to_string())
    } else {
        None
    };

    // Итоговый файл уже на месте и совпадает (например, сбой между rename и
    // чекпоинтом). Верить одному размеру нельзя: при выключенной проверке
    // хэша чужой файл того же размера не должен считаться готовым — тогда
    // качаем заново (в `.part` и с заменой).
    if slot.size > 0
        && let Ok(m) = tokio::fs::metadata(fs_path(&target)).await
        && m.len() == slot.size
    {
        let ok = match (algo, expected.clone()) {
            (Some(a), Some(exp)) => {
                let path = target.clone();
                match tokio::task::spawn_blocking(move || crate::verify::hash_file(&path, a)).await
                {
                    Ok(Ok(h)) => h.eq_ignore_ascii_case(&exp),
                    _ => false,
                }
            }
            _ => false,
        };
        if ok {
            if tokio::fs::metadata(fs_path(&part)).await.is_ok() {
                let _ = tokio::fs::remove_file(fs_path(&part)).await;
            }
            slot.set_error(None);
            return FileOutcome::Done;
        }
    }

    // Смещение докачки = размер .part на диске (а не сохранённое в базе число).
    let mut offset = match tokio::fs::metadata(fs_path(&part)).await {
        Ok(m) => m.len(),
        Err(_) => 0,
    };
    if slot.size > 0 && offset > slot.size {
        let _ = tokio::fs::remove_file(fs_path(&part)).await;
        offset = 0;
    }

    // Счётчики — к реальному размеру .part.
    let old = slot.bytes_done.swap(offset, Ordering::Relaxed);
    if offset >= old {
        crate::engine::add_task_bytes(rt, (offset - old) as i64);
    } else {
        crate::engine::add_task_bytes(rt, -((old - offset) as i64));
    }

    // Хэш: при докачке дохешируем уже скачанный префикс .part.
    let mut hasher: Option<Hasher> = match algo {
        Some(a) if offset > 0 => match prehash_part(&part, offset, a).await {
            Ok(h) => Some(h),
            Err(e) => return FileOutcome::Failed(format!("не удалось прочитать .part: {e}")),
        },
        Some(a) => Some(Hasher::new(a)),
        None => None,
    };

    slot.set_error(None);
    slot.set_status(FileStatus::Downloading);
    rt.begin_file(slot.idx);

    let max_attempts = cfg.retries.max(1);
    let mut attempts: u32 = 0;
    let mut last_err = String::from("не удалось скачать файл");

    'attempts: loop {
        if slot.status() == FileStatus::Skipped {
            // Файл отметили «не скачивать», пока он качался: чистим .part.
            let cur = slot.bytes_done.swap(0, Ordering::Relaxed);
            if cur > 0 {
                crate::engine::add_task_bytes(rt, -(cur as i64));
            }
            let _ = tokio::fs::remove_file(fs_path(&part)).await;
            return FileOutcome::Skipped;
        }
        if rt.cancel.is_cancelled() {
            slot.set_status(FileStatus::Paused);
            return FileOutcome::Stopped;
        }
        if attempts >= max_attempts {
            return FileOutcome::Failed(last_err);
        }
        attempts += 1;

        // 1–2) Получить поток файла. Google качает напрямую по ID через
        // Drive API (ключ в заголовке), Яндекс/Mail.ru — свежая ссылка + Range.
        let resp = if matches!(source, PublicSource::GoogleDrive { .. }) {
            match engine
                .google()
                .download_start(&slot.remote_path, offset)
                .await
            {
                Ok(r) => r,
                Err(e) => {
                    last_err = format!("скачивание файла: {e}");
                    if e.is_retryable() && attempts < max_attempts {
                        let d = match e.retry_after() {
                            Some(secs) => Duration::from_secs(secs.min(MAX_RETRY_AFTER_SECS)),
                            None => backoff(cfg, attempts),
                        };
                        if sleep_cancel(rt, d).await {
                            slot.set_status(FileStatus::Paused);
                            return FileOutcome::Stopped;
                        }
                        continue 'attempts;
                    }
                    return FileOutcome::Failed(last_err);
                }
            }
        } else {
            let href_res = match &source {
                PublicSource::Yandex { key } => {
                    engine
                        .api
                        .public_download_href(key, path_param(&slot.remote_path))
                        .await
                }
                // Облако Mail.ru: `remote_path` — полный weblink файла.
                PublicSource::MailRu { .. } => engine.mailru().file_url(&slot.remote_path).await,
                PublicSource::GoogleDrive { .. } => unreachable!(),
            };
            let href = match href_res {
                Ok(h) => h,
                Err(e) => {
                    last_err = format!("ссылка на скачивание: {e}");
                    if e.is_retryable() && attempts < max_attempts {
                        if sleep_cancel(rt, backoff(cfg, attempts)).await {
                            slot.set_status(FileStatus::Paused);
                            return FileOutcome::Stopped;
                        }
                        continue 'attempts;
                    }
                    return FileOutcome::Failed(last_err);
                }
            };
            match engine.api.download_start(&href, offset).await {
                Ok(r) => r,
                Err(e) => {
                    last_err = format!("запрос файла: {e}");
                    if attempts < max_attempts {
                        if sleep_cancel(rt, backoff(cfg, attempts)).await {
                            slot.set_status(FileStatus::Paused);
                            return FileOutcome::Stopped;
                        }
                        continue 'attempts;
                    }
                    return FileOutcome::Failed(last_err);
                }
            }
        };
        let status = resp.status().as_u16();
        let finalize: bool;

        if status == 416 {
            if slot.size > 0 && offset == slot.size {
                finalize = true;
            } else {
                let _ = tokio::fs::remove_file(fs_path(&part)).await;
                reset_file_progress(rt, slot, &mut offset, &mut hasher, algo);
                last_err = "HTTP 416".into();
                continue 'attempts;
            }
        } else if status == 401 || status == 403 || status == 410 {
            // Ссылка протухла/недоступна — следующая попытка возьмёт новую.
            last_err = format!("HTTP {status} (ссылка недействительна)");
            if attempts < max_attempts {
                if sleep_cancel(rt, backoff(cfg, attempts)).await {
                    slot.set_status(FileStatus::Paused);
                    return FileOutcome::Stopped;
                }
                continue 'attempts;
            }
            return FileOutcome::Failed(last_err);
        } else if status == 429 || status >= 500 {
            last_err = format!("HTTP {status}");
            let d = retry_after(&resp).unwrap_or_else(|| backoff(cfg, attempts));
            if attempts < max_attempts {
                if sleep_cancel(rt, d).await {
                    slot.set_status(FileStatus::Paused);
                    return FileOutcome::Stopped;
                }
                continue 'attempts;
            }
            return FileOutcome::Failed(last_err);
        } else if status == 200 || status == 206 {
            if status == 206
                && let Err(msg) = check_partial_content(&resp, offset, slot.size)
            {
                // Не пишем в .part: ответ сервера не про тот кусок файла.
                drop(resp);
                let _ = tokio::fs::remove_file(fs_path(&part)).await;
                reset_file_progress(rt, slot, &mut offset, &mut hasher, algo);
                last_err = format!("некорректный ответ сервера: {msg}");
                if attempts < max_attempts {
                    if sleep_cancel(rt, backoff(cfg, attempts)).await {
                        slot.set_status(FileStatus::Paused);
                        return FileOutcome::Stopped;
                    }
                    continue 'attempts;
                }
                return FileOutcome::Failed(last_err);
            }
            let truncate = status == 200 && offset > 0;
            if truncate {
                // Сервер проигнорировал Range — начинаем файл с нуля.
                crate::engine::add_task_bytes(rt, -(offset as i64));
                offset = 0;
                slot.bytes_done.store(0, Ordering::Relaxed);
                hasher = algo.map(Hasher::new);
            }
            match stream_body(
                engine,
                resp,
                &part,
                truncate,
                &mut offset,
                rt,
                slot,
                &mut hasher,
            )
            .await
            {
                StreamEnd::Stopped => {
                    slot.set_status(FileStatus::Paused);
                    return FileOutcome::Stopped;
                }
                StreamEnd::Skipped => {
                    let cur = slot.bytes_done.swap(0, Ordering::Relaxed);
                    if cur > 0 {
                        crate::engine::add_task_bytes(rt, -(cur as i64));
                    }
                    let _ = tokio::fs::remove_file(fs_path(&part)).await;
                    return FileOutcome::Skipped;
                }
                StreamEnd::Error(msg) => {
                    last_err = format!("обрыв загрузки: {msg}");
                    if let Err(e) =
                        resync_after_error(&part, rt, slot, &mut offset, &mut hasher, algo).await
                    {
                        last_err = format!("{last_err}; {e}");
                        return FileOutcome::Failed(last_err);
                    }
                    if attempts < max_attempts {
                        if sleep_cancel(rt, backoff(cfg, attempts)).await {
                            slot.set_status(FileStatus::Paused);
                            return FileOutcome::Stopped;
                        }
                        continue 'attempts;
                    }
                    return FileOutcome::Failed(last_err);
                }
                StreamEnd::Eof => finalize = true,
            }
        } else {
            last_err = format!("HTTP {status}");
            return FileOutcome::Failed(last_err);
        }

        if !finalize {
            continue 'attempts;
        }

        // Проверка размера.
        if slot.size > 0 && offset < slot.size {
            last_err = format!("файл не докачан ({offset} из {})", slot.size);
            if attempts < max_attempts {
                if sleep_cancel(rt, backoff(cfg, attempts)).await {
                    slot.set_status(FileStatus::Paused);
                    return FileOutcome::Stopped;
                }
                continue 'attempts;
            }
            return FileOutcome::Failed(last_err);
        }
        if slot.size > 0 && offset > slot.size {
            return FileOutcome::Failed("сервер вернул больше данных, чем размер файла".into());
        }

        // Проверка хэша (SHA-256 предпочтительно, MD5 — fallback).
        if let (Some(h), Some(exp)) = (hasher.take(), expected.clone()) {
            let actual = h.finalize_hex();
            if !actual.eq_ignore_ascii_case(&exp) {
                last_err = format!("хэш не совпал: ожидался {exp}, получен {actual}");
                let _ = tokio::fs::remove_file(fs_path(&part)).await;
                reset_file_progress(rt, slot, &mut offset, &mut hasher, algo);
                if attempts < max_attempts {
                    if sleep_cancel(rt, backoff(cfg, attempts)).await {
                        slot.set_status(FileStatus::Paused);
                        return FileOutcome::Stopped;
                    }
                    continue 'attempts;
                }
                return FileOutcome::Failed(last_err);
            }
        }

        // Готово: сбрасываем данные `.part` на диск (FlushFileBuffers /
        // fsync), и только потом переименовываем — иначе при пропаже питания
        // итоговый файл может оказаться недописанным, а задача «готово».
        if let Err(e) = sync_file_before_rename(&part).await {
            return FileOutcome::Failed(e);
        }
        if let Err(e) = tokio::fs::rename(fs_path(&part), fs_path(&target)).await {
            return FileOutcome::Failed(format!(
                "не удалось переименовать {}: {e}",
                part.display()
            ));
        }
        slot.set_error(None);
        return FileOutcome::Done;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn sync_before_rename_flushes_and_renames() {
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join("a.bin.part");
        let target = dir.path().join("a.bin");
        std::fs::write(&part, b"payload").unwrap();
        sync_file_before_rename(&part).await.expect("sync_all");
        tokio::fs::rename(fs_path(&part), fs_path(&target))
            .await
            .unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"payload");
        assert!(!part.exists());
    }

    #[test]
    fn content_range_parser_rejects_bad_headers() {
        assert_eq!(parse_content_range("bytes 0-99/100"), Some((0, Some(100))));
        assert_eq!(
            parse_content_range("bytes 150000-399999/400000"),
            Some((150000, Some(400000)))
        );
        assert_eq!(parse_content_range("bytes 5-9/*"), Some((5, None)));
        assert_eq!(parse_content_range("bytes 10-5/100"), None);
        assert_eq!(parse_content_range("bytes 0-100/100"), None);
        assert_eq!(parse_content_range("bytes 0-99/0"), None);
        assert_eq!(parse_content_range("bytes */100"), None);
        assert_eq!(parse_content_range("items 0-99/100"), None);
        assert_eq!(parse_content_range("bytes 0-99"), None);
        assert_eq!(parse_content_range("bytes a-b/100"), None);
    }

    #[test]
    fn retry_after_is_capped_for_huge_server_values() {
        assert_eq!(capped_retry_after(15), Duration::from_secs(15));
        assert_eq!(
            capped_retry_after(86_400),
            Duration::from_secs(MAX_RETRY_AFTER_SECS)
        );
        assert_eq!(
            capped_retry_after(u64::MAX),
            Duration::from_secs(MAX_RETRY_AFTER_SECS)
        );
    }

    #[test]
    fn sanitize_strips_windows_illegal_chars() {
        let bad = ['<', '>', ':', '"', '/', '\\', '|', '?', '*'];
        for raw in [
            "a<b>:c?.txt",
            "foo/bar\\baz.bin",
            "..",
            "../..",
            "   ",
            "CON",
            "имя: с двоеточием.txt",
        ] {
            let s = sanitize_name(raw);
            assert!(!s.is_empty(), "пустое имя для {raw:?}");
            assert!(!s.contains(bad), "недопустимый символ в {s:?} (из {raw:?})");
            assert_ne!(s, "..");
            assert!(!s.ends_with('.') && !s.ends_with(' '));
        }
        assert!(sanitize_name("обычное имя.txt").contains("обычное"));
    }

    #[test]
    fn path_param_for_single_public_file_is_none() {
        assert_eq!(path_param("/"), None);
        assert_eq!(path_param(""), None);
        assert_eq!(path_param("/dir/f.bin"), Some("/dir/f.bin"));
    }

    #[test]
    fn sanitize_truncates_long_name_so_part_fits() {
        let raw = format!("{}.mp4", "Ф".repeat(300));
        let name = sanitize_name(&raw);
        assert!(
            local_name_len(&name) <= MAX_LOCAL_NAME_UNITS,
            "единиц: {}",
            local_name_len(&name)
        );
        assert!(name.ends_with(".mp4"), "расширение сохранено: {name}");
        let part = crate::verify::part_path(Path::new(&name));
        let part_name = part.file_name().unwrap().to_string_lossy().to_string();
        assert!(
            local_name_len(&part_name) <= 255,
            "имя .part: {}",
            local_name_len(&part_name)
        );
    }

    #[test]
    fn unique_local_is_case_insensitive_and_keeps_name_limit() {
        let mut seen = HashSet::new();
        let a = unique_local(Path::new("dir"), "File.mp4", &mut seen);
        let b = unique_local(Path::new("dir"), "file.mp4", &mut seen);
        if cfg!(any(windows, target_os = "macos")) {
            assert_eq!(a, PathBuf::from("dir").join("File.mp4"));
            assert_eq!(b, PathBuf::from("dir").join("file (1).mp4"));
        } else {
            assert_ne!(a, b);
        }
        let long = sanitize_name(&format!("{}.mkv", "x".repeat(300)));
        let mut seen2 = HashSet::new();
        let first = unique_local(Path::new("d"), &long, &mut seen2);
        let second = unique_local(Path::new("d"), &long, &mut seen2);
        assert_ne!(first, second);
        let fname = second.file_name().unwrap().to_string_lossy().to_string();
        assert_eq!(local_name_len(&fname), MAX_LOCAL_NAME_UNITS);
        assert!(fname.ends_with(".mkv"), "{fname}");
        assert!(fname.contains(" (1)"), "{fname}");
        let pn = crate::verify::part_path(&second)
            .file_name()
            .unwrap()
            .to_string_lossy()
            .to_string();
        assert!(local_name_len(&pn) <= 255);
        // Имя после санитизации и суффикса не должно повторять уже занятое без учёта регистра.
        assert_ne!(path_key(&first), path_key(&second));
    }
}
