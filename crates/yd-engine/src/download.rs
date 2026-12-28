//! Загрузка по публичной ссылке: рекурсивный обход, пул воркеров,
//! Range-докачка из `.part`, инкрементальный хэш, ретраи.

use crate::engine::{Engine, EngineConfig, FileSlot, TaskRuntime};
use crate::verify::{part_path, Hasher};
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
use yd_core::{FileStatus, HashAlgo, TaskOptions, TaskSource};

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

    fn seen(&self) -> HashSet<PathBuf> {
        self.files.iter().map(|f| f.local_rel.clone()).collect()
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
    let s = sanitize_filename::sanitize(raw);
    let s = s.trim().trim_end_matches(['.', ' ']).trim_start();
    if s.is_empty() || s == "." || s == ".." {
        "unnamed".to_string()
    } else {
        s.to_string()
    }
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
            });
            ScanState {
                root_title,
                root_name,
                pending,
                files: Vec::new(),
            }
        }
    };

    let mut seen: HashSet<PathBuf> = state.seen();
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
                });
            } else if item.is_file() {
                let remote = item.path.clone().unwrap_or_default();
                let size = item.size.unwrap_or(0);
                let mut local_rel = front.prefix.join(&name);
                // Страховка от коллизий имён после санитизации.
                let mut n = 1u32;
                while !seen.insert(local_rel.clone()) {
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
                    let parent = local_rel
                        .parent()
                        .map(|p| p.to_path_buf())
                        .unwrap_or_default();
                    local_rel = parent.join(format!("{stem} ({n}){ext}"));
                    n += 1;
                }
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
fn unique_local(prefix: &Path, name: &str, seen: &mut HashSet<PathBuf>) -> PathBuf {
    let mut local_rel = prefix.join(name);
    let mut n = 1u32;
    while !seen.insert(local_rel.clone()) {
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
        let parent = local_rel
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_default();
        local_rel = parent.join(format!("{stem} ({n}){ext}"));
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
            });
            ScanState {
                root_title,
                root_name,
                pending,
                files: Vec::new(),
            }
        }
    };

    let mut seen: HashSet<PathBuf> = state.seen();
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

fn retry_after(resp: &reqwest::Response) -> Option<Duration> {
    resp.headers()
        .get(reqwest::header::RETRY_AFTER)?
        .to_str()
        .ok()?
        .trim()
        .parse::<u64>()
        .ok()
        .map(Duration::from_secs)
}

/// Сон с отменой: `true` — отменили (пауза/отмена задачи).
pub(crate) async fn sleep_cancel(rt: &TaskRuntime, d: Duration) -> bool {
    sleep_cancel_token(&rt.cancel, d).await
}

async fn prehash_part(part: &Path, offset: u64, algo: HashAlgo) -> std::io::Result<Hasher> {
    let part = part.to_path_buf();
    tokio::task::spawn_blocking(move || -> std::io::Result<Hasher> {
        let mut f = std::fs::File::open(&part)?;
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
    let real = tokio::fs::metadata(part).await.map(|m| m.len()).unwrap_or(0);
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
            Some(a) if real > 0 => Some(prehash_part(part, real, a).await.map_err(|e| e.to_string())?),
            Some(a) => Some(Hasher::new(a)),
            None => None,
        };
    }
    Ok(())
}

/// Потоково пишем тело ответа в `.part`, попутно обновляя хэш и счётчики.
#[allow(clippy::too_many_arguments)]
async fn stream_body(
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
    let mut file = match opts.open(part).await {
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
                    if !buf.is_empty() {
                        if let Err(e) = file.write_all(&buf).await {
                            return StreamEnd::Error(e.to_string());
                        }
                    }
                    let _ = file.flush().await;
                    return StreamEnd::Eof;
                }
                Some(Ok(bytes)) => {
                    if slot.status() == FileStatus::Skipped {
                        let _ = file.flush().await;
                        return StreamEnd::Skipped;
                    }
                    if let Some(h) = hasher.as_mut() {
                        h.update(&bytes);
                    }
                    let n = bytes.len() as u64;
                    *offset += n;
                    slot.bytes_done.fetch_add(n, Ordering::Relaxed);
                    crate::engine::add_task_bytes(rt, n as i64);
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
    if let Some(parent) = target.parent() {
        if let Err(e) = tokio::fs::create_dir_all(parent).await {
            return FileOutcome::Failed(format!(
                "не удалось создать папку {}: {e}",
                parent.display()
            ));
        }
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

    // Итоговый файл уже на месте и совпадает (например, сбой между rename и чекпоинтом).
    if slot.size > 0 {
        if let Ok(m) = tokio::fs::metadata(&target).await {
            if m.len() == slot.size {
                let ok = match (algo, expected.clone()) {
                    (Some(a), Some(exp)) => {
                        let path = target.clone();
                        match tokio::task::spawn_blocking(move || crate::verify::hash_file(&path, a)).await
                        {
                            Ok(Ok(h)) => h.eq_ignore_ascii_case(&exp),
                            _ => false,
                        }
                    }
                    _ => true,
                };
                if ok {
                    if part.exists() {
                        let _ = tokio::fs::remove_file(&part).await;
                    }
                    slot.set_error(None);
                    return FileOutcome::Done;
                }
            }
        }
    }

    // Смещение докачки = размер .part на диске (а не сохранённое в базе число).
    let mut offset = match tokio::fs::metadata(&part).await {
        Ok(m) => m.len(),
        Err(_) => 0,
    };
    if slot.size > 0 && offset > slot.size {
        let _ = tokio::fs::remove_file(&part).await;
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
            let _ = tokio::fs::remove_file(&part).await;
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

        // 1) Свежая ссылка перед каждой попыткой (href живёт ограниченно).
        let href_res = match &source {
            PublicSource::Yandex { key } => {
                engine
                    .api
                    .public_download_href(key, path_param(&slot.remote_path))
                    .await
            }
            // Облако Mail.ru: `remote_path` — полный weblink файла.
            PublicSource::MailRu { .. } => engine.mailru().file_url(&slot.remote_path).await,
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

        // 2) Запрос файла с Range.
        let resp = match engine.api.download_start(&href, offset).await {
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
        };
        let status = resp.status().as_u16();
        let finalize: bool;

        if status == 416 {
            if slot.size > 0 && offset == slot.size {
                finalize = true;
            } else {
                let _ = tokio::fs::remove_file(&part).await;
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
            let truncate = status == 200 && offset > 0;
            if truncate {
                // Сервер проигнорировал Range — начинаем файл с нуля.
                crate::engine::add_task_bytes(rt, -(offset as i64));
                offset = 0;
                slot.bytes_done.store(0, Ordering::Relaxed);
                hasher = algo.map(Hasher::new);
            }
            match stream_body(resp, &part, truncate, &mut offset, rt, slot, &mut hasher).await {
                StreamEnd::Stopped => {
                    slot.set_status(FileStatus::Paused);
                    return FileOutcome::Stopped;
                }
                StreamEnd::Skipped => {
                    let cur = slot.bytes_done.swap(0, Ordering::Relaxed);
                    if cur > 0 {
                        crate::engine::add_task_bytes(rt, -(cur as i64));
                    }
                    let _ = tokio::fs::remove_file(&part).await;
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
                let _ = tokio::fs::remove_file(&part).await;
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

        // Готово: .part → итоговое имя.
        if let Err(e) = tokio::fs::rename(&part, &target).await {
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

    #[test]
    fn sanitize_strips_windows_illegal_chars() {
        let bad = ['<', '>', ':', '"', '/', '\\', '|', '?', '*'];
        for raw in ["a<b>:c?.txt", "foo/bar\\baz.bin", "..", "../..", "   ", "CON", "имя: с двоеточием.txt"] {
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
}
