//! Выгрузка файлов и папок на свой Яндекс.Диск.
//!
//! Алгоритм:
//! 1. обход локальных путей (папки рекурсивно): файлы → слоты задачи,
//!    папки → `create_folder` (409 «уже существует» — ок);
//! 2. на каждый файл: свежий `upload_href(path, overwrite)` → `PUT` тела файла
//!    потоком (чанки 256 КБ) с прогрессом по отправленным байтам;
//! 3. параллельность — N файлов одновременно; ретраи на 429/5xx/сеть
//!    (свежий href на каждую попытку — живёт 30 минут);
//! 4. `overwrite=false` и файл уже есть на Диске (409) → файл «пропущен»;
//! 5. большие файлы (> `EngineConfig::upload_chunk_bytes`) режутся на чанки
//!    с `Content-Range: bytes <start>-<end>/<total>`; при обрыве/503/429
//!    повторяется только текущий чанк с того же места, при устаревшей ссылке
//!    (403/404/410/412) берётся новая ссылка и файл грузится заново;
//! 6. перед отправкой и перед каждым чанком сверяются размер и mtime файла
//!    (файл не должен меняться после обхода), а после завершения (в т.ч. при
//!    `202 Accepted`) результат проверяется на Диске:
//!    `GET /v1/disk/resources?fields=size,md5` (размер + локальный MD5).

use crate::download::{backoff, sleep_cancel};
use crate::engine::{Engine, EngineConfig, FileSlot, TaskRuntime, add_task_bytes};
use crate::verify::hash_file;
use std::collections::{HashMap, VecDeque};
use std::io::SeekFrom;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio_util::sync::CancellationToken;
use yd_api::ApiError;
use yd_core::{FileStatus, HashAlgo, fs_path};

/// Размер чанка чтения файла при выгрузке.
const CHUNK_BYTES: usize = 256 * 1024;

/// Кэш созданных на Диске папок на время задачи: каждая папка создаётся
/// один раз (даже если в ней тысячи файлов и они ретраятся), разные папки
/// создаются параллельно — воркеры ждут только свою папку.
#[derive(Default)]
pub(crate) struct FolderCache {
    slots: tokio::sync::Mutex<HashMap<String, Arc<tokio::sync::Mutex<bool>>>>,
}

impl FolderCache {
    async fn slot(&self, dir: &str) -> Arc<tokio::sync::Mutex<bool>> {
        let mut m = self.slots.lock().await;
        m.entry(dir.to_string())
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(false)))
            .clone()
    }

    async fn forget(&self, dir: &str, slot: &Arc<tokio::sync::Mutex<bool>>) {
        let mut m = self.slots.lock().await;
        if m.get(dir).is_some_and(|s| Arc::ptr_eq(s, slot)) {
            m.remove(dir);
        }
    }
}

/// Итог обеспечения папки на Диске.
pub(crate) enum FolderOutcome {
    Ok,
    Stopped,
    Failed(String),
}

/// По-русски объяснить частые ошибки выгрузки, которые Яндекс отдаёт сырым
/// JSON (413 размер по тарифу, 423 месячный лимит загрузки, 507 место).
pub(crate) fn explain_upload_error(e: &ApiError) -> String {
    let raw = e.to_string();
    match e {
        ApiError::Api { status: 413, .. } => format!(
            "файл больше допустимого размера для вашего тарифа Яндекс.Диска (HTTP 413): {raw}"
        ),
        ApiError::Api {
            status: 423, code, ..
        } => {
            if code.eq_ignore_ascii_case("UPLOAD_TRAFFIC_LIMIT_EXCEEDED") {
                "исчерпан месячный лимит загрузки на Яндекс.Диск (UPLOAD_TRAFFIC_LIMIT_EXCEEDED, HTTP 423) — попробуйте в следующем месяце или смените тариф".to_string()
            } else {
                format!("загрузка на Яндекс.Диск заблокирована (HTTP 423): {raw}")
            }
        }
        ApiError::Api { status: 507, .. } => {
            "на Яндекс.Диске недостаточно места (HTTP 507): освободите место или смените тариф"
                .to_string()
        }
        ApiError::Api { status, .. } if matches!(*status, 401 | 403) => format!(
            "Яндекс.Диск не принял токен или запретил доступ (HTTP {status}): проверьте, что аккаунт подключён — {raw}"
        ),
        _ => raw,
    }
}

fn fmt_bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["Б", "КБ", "МБ", "ГБ", "ТБ"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{n} Б")
    } else {
        format!("{v:.1} {}", UNITS[i])
    }
}

/// Предупреждение до старта выгрузки, если суммарный объём файлов больше
/// свободного места на Диске (`None` — места достаточно/неизвестно).
pub(crate) fn insufficient_space_message(required: u64, total: u64, used: u64) -> Option<String> {
    let free = total.saturating_sub(used);
    if required > free {
        Some(format!(
            "недостаточно места на Яндекс.Диске: для выгрузки нужно {}, свободно {} (занято {} из {})",
            fmt_bytes(required),
            fmt_bytes(free),
            fmt_bytes(used),
            fmt_bytes(total)
        ))
    } else {
        None
    }
}

/// Создать папку на Диске с ретраями (409 уже существует — ок, как в
/// `DiskClient::create_folder`). Возвращает `Stopped` при паузе/отмене.
async fn create_folder_with_retry(
    engine: &Arc<Engine>,
    rt: &TaskRuntime,
    dir: &str,
) -> FolderOutcome {
    let cfg = &engine.config;
    let max_attempts = cfg.retries.max(1);
    let mut failures: u32 = 0;
    loop {
        if rt.cancel.is_cancelled() {
            return FolderOutcome::Stopped;
        }
        match engine.api.create_folder(dir).await {
            Ok(()) => return FolderOutcome::Ok,
            Err(e) => {
                if !e.is_retryable() || failures + 1 >= max_attempts {
                    return FolderOutcome::Failed(format!(
                        "папка {dir}: {}",
                        explain_upload_error(&e)
                    ));
                }
                failures += 1;
                if sleep_cancel(rt, failure_delay(&e, cfg, failures)).await {
                    return FolderOutcome::Stopped;
                }
            }
        }
    }
}

/// Создать папку один раз на задачу (кэш + параллельность): повторные файлы
/// и ретраи не шлют `create_folder` заново, воркеры в одной папке ждут
/// первого создания, разные папки создаются одновременно.
pub(crate) async fn ensure_folder_cached(
    engine: &Arc<Engine>,
    rt: &TaskRuntime,
    dir: &str,
) -> FolderOutcome {
    let slot = rt.folder_cache.slot(dir).await;
    let mut created = slot.lock().await;
    if *created {
        return FolderOutcome::Ok;
    }
    let res = create_folder_with_retry(engine, rt, dir).await;
    match res {
        FolderOutcome::Ok => {
            *created = true;
            FolderOutcome::Ok
        }
        FolderOutcome::Stopped => {
            drop(created);
            rt.folder_cache.forget(dir, &slot).await;
            FolderOutcome::Stopped
        }
        FolderOutcome::Failed(e) => {
            drop(created);
            rt.folder_cache.forget(dir, &slot).await;
            FolderOutcome::Failed(e)
        }
    }
}

/// Файл, найденный обходом локальных путей.
#[derive(Clone, Debug)]
pub struct LocalFile {
    /// Абсолютный локальный путь.
    pub local_abs: PathBuf,
    /// Путь на Диске (например `/backups/ролик/a.mp4`).
    pub remote_path: String,
    pub size: u64,
    /// Время изменения файла на момент обхода (мс Unix).
    pub mtime_ms: Option<u64>,
}

/// Время изменения файла (мс Unix).
fn meta_mtime_ms(meta: &std::fs::Metadata) -> Option<u64> {
    meta.modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_millis() as u64)
}

/// Результат обхода локальных путей.
#[derive(Clone, Debug, Default)]
pub struct UploadScan {
    /// Папки, которые надо создать на Диске (включая корни выгружаемых папок).
    pub dirs: Vec<String>,
    pub files: Vec<LocalFile>,
}

/// Папка на Диске: `/`, `/backups`, без хвостового `/`; пустое/`\` → `/`.
pub fn normalize_remote_dir(raw: &str) -> String {
    let s = raw.trim().replace('\\', "/");
    let s = s.trim_end_matches('/').to_string();
    if s.is_empty() {
        "/".to_string()
    } else if s.starts_with('/') {
        s
    } else {
        format!("/{s}")
    }
}

/// Склеить путь на Диске: `join_remote("/backups", "a.mp4")` → `/backups/a.mp4`.
pub fn join_remote(dir: &str, name: &str) -> String {
    let d = dir.trim_end_matches('/');
    if d.is_empty() {
        format!("/{name}")
    } else {
        format!("{d}/{name}")
    }
}

/// Родительская папка пути на Диске (`None` — корень).
fn remote_parent(path: &str) -> Option<String> {
    let i = path.rfind('/')?;
    if i == 0 {
        None
    } else {
        Some(path[..i].to_string())
    }
}

/// Обойти локальные пути: файлы → список файлов с путями на Диске,
/// папки — рекурсивно (пустые папки тоже попадают в `dirs`).
/// Блокирующая функция (вызывать через `spawn_blocking`).
pub fn scan_local(
    paths: &[PathBuf],
    remote_dir: &str,
    cancel: &CancellationToken,
) -> Result<UploadScan, String> {
    let root = normalize_remote_dir(remote_dir);
    let mut scan = UploadScan::default();
    for p in paths {
        if cancel.is_cancelled() {
            break;
        }
        let meta = std::fs::metadata(fs_path(p)).map_err(|e| format!("{}: {e}", p.display()))?;
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .ok_or_else(|| format!("у пути нет имени: {}", p.display()))?;
        if meta.is_file() {
            scan.files.push(LocalFile {
                local_abs: p.clone(),
                remote_path: join_remote(&root, &name),
                size: meta.len(),
                mtime_ms: meta_mtime_ms(&meta),
            });
        } else if meta.is_dir() {
            let remote_sub = join_remote(&root, &name);
            scan.dirs.push(remote_sub.clone());
            walk_dir(p, &remote_sub, &mut scan, cancel)?;
        }
    }
    Ok(scan)
}

fn walk_dir(
    local: &Path,
    remote: &str,
    scan: &mut UploadScan,
    cancel: &CancellationToken,
) -> Result<(), String> {
    let rd = std::fs::read_dir(fs_path(local)).map_err(|e| format!("{}: {e}", local.display()))?;
    let mut entries = Vec::new();
    for e in rd {
        if cancel.is_cancelled() {
            return Ok(());
        }
        entries.push(e.map_err(|e| format!("{}: {e}", local.display()))?);
    }
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        if cancel.is_cancelled() {
            return Ok(());
        }
        // Обычный путь (без verbatim-префикса) для базы/UI; к файловой
        // системе обращаемся через fs_path.
        let entry_path = local.join(e.file_name());
        let ft = e
            .file_type()
            .map_err(|err| format!("{}: {err}", entry_path.display()))?;
        let name = e.file_name().to_string_lossy().to_string();
        if ft.is_dir() {
            let r = join_remote(remote, &name);
            scan.dirs.push(r.clone());
            walk_dir(&entry_path, &r, scan, cancel)?;
        } else if ft.is_file() {
            let meta = e
                .metadata()
                .map_err(|err| format!("{}: {err}", entry_path.display()))?;
            scan.files.push(LocalFile {
                local_abs: entry_path,
                remote_path: join_remote(remote, &name),
                size: meta.len(),
                mtime_ms: meta_mtime_ms(&meta),
            });
        }
        // символические ссылки и прочее пропускаем
    }
    Ok(())
}

/// Максимальный возраст upload-ссылки, после которого берём новую и
/// начинаем файл с нуля (Яндекс выдаёт ссылку на 30 минут).
const UPLOAD_LINK_MAX_AGE: Duration = Duration::from_secs(25 * 60);

/// Поток тела файла (ограничен `remaining` байтами) с подсчётом отправленных
/// байт в слот задачи.
fn progress_stream(
    file: tokio::fs::File,
    remaining: u64,
    slots: Arc<Vec<FileSlot>>,
    idx: u32,
    rt: Arc<TaskRuntime>,
    speed: Arc<crate::limits::SpeedLimiter>,
) -> impl futures::Stream<Item = std::io::Result<bytes::Bytes>> + Send + 'static {
    futures::stream::unfold(Some((file, vec![0u8; CHUNK_BYTES], remaining)), move |st| {
        let slots = slots.clone();
        let rt = rt.clone();
        let speed = speed.clone();
        async move {
            let (mut file, mut buf, mut remaining) = st?;
            if remaining == 0 {
                return None;
            }
            let want = (remaining.min(buf.len() as u64)) as usize;
            match file.read(&mut buf[..want]).await {
                Ok(0) => None,
                Ok(n) => {
                    if !speed.throttle(n as u64, &rt.cancel).await {
                        return None;
                    }
                    if let Some(slot) = slots.get(idx as usize) {
                        slot.bytes_done.fetch_add(n as u64, Ordering::Relaxed);
                    }
                    add_task_bytes(&rt, n as i64);
                    crate::engine::add_task_active_bytes(&rt, n as u64);
                    remaining -= n as u64;
                    Some((
                        Ok(bytes::Bytes::copy_from_slice(&buf[..n])),
                        Some((file, buf, remaining)),
                    ))
                }
                Err(e) => Some((Err(e), None)),
            }
        }
    })
}

fn reset_file_progress(slot: &FileSlot, rt: &TaskRuntime) {
    let sent = slot.bytes_done.swap(0, Ordering::Relaxed);
    if sent > 0 {
        add_task_bytes(rt, -(sent as i64));
    }
}

/// Выставить прогресс файла в точное значение (confirmed bytes).
fn set_file_progress(slot: &FileSlot, rt: &TaskRuntime, value: u64) {
    let prev = slot.bytes_done.swap(value, Ordering::Relaxed);
    add_task_bytes(rt, value as i64 - prev as i64);
}

/// Задержка перед повтором: `Retry-After` (≤ 300 с) или backoff.
fn failure_delay(e: &ApiError, cfg: &EngineConfig, attempt: u32) -> Duration {
    match e.retry_after() {
        Some(secs) => Duration::from_secs(secs.min(300)),
        None => backoff(cfg, attempt),
    }
}

/// Проверить, что локальный файл не изменился после обхода (размер и mtime).
/// `baseline_mtime` заполняется при первом вызове, если обход mtime не сохранил.
async fn check_local(
    path: &Path,
    slot: &FileSlot,
    baseline_mtime: &mut Option<u64>,
) -> Result<(), String> {
    let meta = tokio::fs::metadata(fs_path(path))
        .await
        .map_err(|e| format!("файл {}: {e}", path.display()))?;
    if meta.len() != slot.size {
        return Err(format!(
            "файл изменился после обхода: размер {} вместо {}",
            meta.len(),
            slot.size
        ));
    }
    let now = meta_mtime_ms(&meta);
    if let Some(exp) = slot.local_mtime_ms
        && now != Some(exp)
    {
        return Err(format!(
            "файл изменился после обхода: время изменения {} вместо {exp}",
            now.map(|v| v.to_string()).unwrap_or_else(|| "нет".into())
        ));
    }
    match *baseline_mtime {
        Some(exp) if now != Some(exp) => {
            return Err("файл изменился во время выгрузки (время изменения)".into());
        }
        None => *baseline_mtime = now,
        _ => {}
    }
    Ok(())
}

enum Md5Outcome {
    Ok(String),
    Err(String),
    Stopped,
}

/// Локальный MD5 файла (в blocking-пуле, с возможностью отмены по паузе).
async fn local_md5_file(path: PathBuf, rt: &TaskRuntime) -> Md5Outcome {
    let join = tokio::task::spawn_blocking(move || {
        hash_file(&path, HashAlgo::Md5)
            .map(|h| h.to_ascii_lowercase())
            .map_err(|e| e.to_string())
    });
    tokio::select! {
        r = join => match r {
            Ok(Ok(h)) => Md5Outcome::Ok(h),
            Ok(Err(e)) => Md5Outcome::Err(e),
            Err(e) => Md5Outcome::Err(e.to_string()),
        },
        _ = rt.cancel.cancelled() => Md5Outcome::Stopped,
    }
}

enum HrefOutcome {
    Ok(String),
    /// Файл уже есть на Диске при `overwrite=false`.
    Skipped,
    Stopped,
    Failed(String),
}

/// Получить свежую upload-ссылку (ретраи 429/5xx/сети с backoff).
async fn fetch_upload_href(
    engine: &Arc<Engine>,
    rt: &TaskRuntime,
    remote_path: &str,
    overwrite: bool,
) -> HrefOutcome {
    let cfg = &engine.config;
    let max_attempts = cfg.retries.max(1);
    let mut failures: u32 = 0;
    loop {
        if rt.cancel.is_cancelled() {
            return HrefOutcome::Stopped;
        }
        match engine.api.upload_href(remote_path, overwrite).await {
            Ok(link) => return HrefOutcome::Ok(link.href),
            Err(e) => {
                if e.status() == Some(409) {
                    return HrefOutcome::Skipped;
                }
                if !e.is_retryable() || failures + 1 >= max_attempts {
                    return HrefOutcome::Failed(format!(
                        "ссылка на загрузку: {}",
                        explain_upload_error(&e)
                    ));
                }
                failures += 1;
                if sleep_cancel(rt, failure_delay(&e, cfg, failures)).await {
                    return HrefOutcome::Stopped;
                }
            }
        }
    }
}

enum VerifyOutcome {
    Ok,
    Stopped,
    Failed(String),
}

/// Проверить результат выгрузки на Диске: размер и md5. При `202 Accepted`
/// (файл ещё переносится) запрос повторяется с backoff, пока метаданные не
/// совпадут или не кончатся попытки.
async fn verify_uploaded(
    engine: &Arc<Engine>,
    rt: &TaskRuntime,
    remote_path: &str,
    total: u64,
    local_md5: &str,
) -> VerifyOutcome {
    let cfg = &engine.config;
    let max_attempts = cfg.retries.max(1);
    let mut attempt: u32 = 0;
    loop {
        if rt.cancel.is_cancelled() {
            return VerifyOutcome::Stopped;
        }
        attempt += 1;
        match engine.api.resource_size_md5(remote_path).await {
            Ok(meta) => {
                let size_ok = meta.size == Some(total);
                let md5_ok = meta
                    .md5
                    .as_deref()
                    .map(|m| m.eq_ignore_ascii_case(local_md5))
                    .unwrap_or(false);
                if size_ok && md5_ok {
                    return VerifyOutcome::Ok;
                }
                let msg = format!(
                    "проверка на Диске не пройдена для {remote_path}: размер {} (ожидалось {total}), md5 {} (ожидалось {local_md5})",
                    meta.size
                        .map(|v| v.to_string())
                        .unwrap_or_else(|| "нет".into()),
                    meta.md5.as_deref().unwrap_or("нет")
                );
                if attempt >= max_attempts {
                    return VerifyOutcome::Failed(msg);
                }
                // При 202 файл мог ещё переноситься на Диск — ждём и повторяем.
                if sleep_cancel(rt, backoff(cfg, attempt)).await {
                    return VerifyOutcome::Stopped;
                }
            }
            Err(e) if e.status() == Some(404) => {
                if attempt >= max_attempts {
                    return VerifyOutcome::Failed(format!(
                        "проверка на Диске: файл {remote_path} не найден после загрузки"
                    ));
                }
                if sleep_cancel(rt, failure_delay(&e, cfg, attempt)).await {
                    return VerifyOutcome::Stopped;
                }
            }
            Err(e) if e.is_retryable() => {
                if attempt >= max_attempts {
                    return VerifyOutcome::Failed(format!(
                        "проверка на Диске: {}",
                        explain_upload_error(&e)
                    ));
                }
                if sleep_cancel(rt, failure_delay(&e, cfg, attempt)).await {
                    return VerifyOutcome::Stopped;
                }
            }
            Err(e) => {
                return VerifyOutcome::Failed(format!(
                    "проверка на Диске: {}",
                    explain_upload_error(&e)
                ));
            }
        }
    }
}

enum UploadOutcome {
    Done,
    /// Файл уже есть на Диске (`overwrite=false`) — пропущен.
    Skipped,
    Failed(String),
    Stopped,
}

/// Пул воркеров выгрузки: берут файлы из очереди и льют на Диск.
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

        // Блокировка локального файла (не читаем его, пока другая задача
        // пишет/переименовывает его), затем общее разрешение на передачу.
        let local = slot.local_rel.clone();
        let path_lock = engine.path_lock(&local);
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

        match upload_one(&engine, &rt, &slots, idx, slot).await {
            UploadOutcome::Done => {
                slot.set_error(None);
                slot.set_status(FileStatus::Done);
                rt.done_files.fetch_add(1, Ordering::Relaxed);
                rt.end_file(idx);
            }
            UploadOutcome::Skipped => {
                // Файл уже есть на Диске (409): считаем готовым (прогресс 100 %).
                let sent = slot.bytes_done.swap(slot.size, Ordering::Relaxed);
                add_task_bytes(&rt, slot.size as i64 - sent as i64);
                slot.set_error(None);
                slot.set_status(FileStatus::AlreadyExists);
                rt.done_files.fetch_add(1, Ordering::Relaxed);
                rt.end_file(idx);
            }
            UploadOutcome::Failed(msg) => {
                reset_file_progress(slot, &rt);
                slot.set_error(Some(msg));
                slot.set_status(FileStatus::Failed);
                rt.end_file(idx);
            }
            UploadOutcome::Stopped => {
                reset_file_progress(slot, &rt);
                slot.set_error(None);
                slot.set_status(FileStatus::Paused);
                rt.end_file(idx);
                break;
            }
        }
    }
}

/// Итог отправки одного чанка.
enum ChunkSend {
    Accepted(u16),
    Stopped,
    Error(ApiError),
}

async fn upload_one(
    engine: &Arc<Engine>,
    rt: &Arc<TaskRuntime>,
    slots: &Arc<Vec<FileSlot>>,
    idx: u32,
    slot: &FileSlot,
) -> UploadOutcome {
    let cfg = &engine.config;
    let max_attempts = cfg.retries.max(1);
    let max_link_restarts = cfg.retries.max(1);
    let overwrite = rt.task_base().options.overwrite_uploads;
    let chunk_size = cfg.upload_chunk_bytes.max(1);
    let path = slot.local_rel.clone();
    let total = slot.size;

    // 1) Локальный файл не должен был измениться после обхода.
    let mut baseline_mtime = slot.local_mtime_ms;
    if let Err(e) = check_local(&path, slot, &mut baseline_mtime).await {
        return UploadOutcome::Failed(e);
    }
    // 2) Локальный MD5 — для сверки с метаданными Диска после загрузки.
    let local_md5 = match local_md5_file(path.clone(), rt).await {
        Md5Outcome::Ok(h) => h,
        Md5Outcome::Err(e) => {
            return UploadOutcome::Failed(format!("чтение файла {}: {e}", path.display()));
        }
        Md5Outcome::Stopped => return UploadOutcome::Stopped,
    };

    slot.set_status(FileStatus::Uploading);
    slot.set_error(None);
    rt.begin_file(idx);

    // Папка назначения на Диске: создаётся один раз на задачу (кэш), а не
    // на каждый файл/попытку; 409 «уже существует» — ок.
    if let Some(parent) = remote_parent(&slot.remote_path) {
        let res = tokio::select! {
            _ = rt.cancel.cancelled() => FolderOutcome::Stopped,
            r = ensure_folder_cached(engine, rt, &parent) => r,
        };
        match res {
            FolderOutcome::Ok => {}
            FolderOutcome::Stopped => return UploadOutcome::Stopped,
            FolderOutcome::Failed(e) => return UploadOutcome::Failed(e),
        }
    }

    let mut offset: u64 = 0;
    let mut href: Option<String> = None;
    let mut href_at = Instant::now();
    let mut chunk_failures: u32 = 0;
    let mut link_restarts: u32 = 0;
    let mut empty_sent = false;
    let ranged = total > chunk_size;

    'upload: loop {
        if rt.cancel.is_cancelled() {
            return UploadOutcome::Stopped;
        }
        // Ссылки нет или она старше допустимого возраста — берём новую.
        if href.is_none() || href_at.elapsed() >= UPLOAD_LINK_MAX_AGE {
            if href.is_some() {
                // Ссылка устарела: сервер не примет продолжение — грузим заново.
                link_restarts += 1;
                if link_restarts > max_link_restarts {
                    return UploadOutcome::Failed(
                        "ссылка на загрузку истекала несколько раз".into(),
                    );
                }
                offset = 0;
                empty_sent = false;
                chunk_failures = 0;
                set_file_progress(slot, rt, 0);
            }
            match fetch_upload_href(engine, rt, &slot.remote_path, overwrite).await {
                HrefOutcome::Ok(h) => {
                    href = Some(h);
                    href_at = Instant::now();
                }
                HrefOutcome::Skipped => return UploadOutcome::Skipped,
                HrefOutcome::Stopped => return UploadOutcome::Stopped,
                HrefOutcome::Failed(e) => return UploadOutcome::Failed(e),
            }
        }
        let href_now = match href.as_deref() {
            Some(h) => h.to_string(),
            None => continue 'upload,
        };

        let done_sending = (total > 0 && offset >= total) || (total == 0 && empty_sent);
        if done_sending {
            // Файл не должен меняться и после последнего чанка.
            if let Err(e) = check_local(&path, slot, &mut baseline_mtime).await {
                return UploadOutcome::Failed(e);
            }
            match verify_uploaded(engine, rt, &slot.remote_path, total, &local_md5).await {
                VerifyOutcome::Ok => {
                    set_file_progress(slot, rt, total);
                    rt.end_file(idx);
                    return UploadOutcome::Done;
                }
                VerifyOutcome::Stopped => return UploadOutcome::Stopped,
                VerifyOutcome::Failed(msg) => return UploadOutcome::Failed(msg),
            }
        }

        // Перед каждым чанком сверяем размер/mtime локального файла.
        if let Err(e) = check_local(&path, slot, &mut baseline_mtime).await {
            return UploadOutcome::Failed(e);
        }
        let remaining = total.saturating_sub(offset);
        let len = remaining.min(chunk_size);
        let send = {
            let path = path.clone();
            let slots = slots.clone();
            let rt_for_body = rt.clone();
            let engine = engine.clone();
            let href_now = href_now.clone();
            // Тело и запрос создаются в отдельной задаче-ветке select, чтобы
            // пауза/отмена сразу обрывала передачу.
            async move {
                let mut file = match tokio::fs::File::open(fs_path(&path)).await {
                    Ok(f) => f,
                    Err(e) => {
                        return ChunkSend::Error(ApiError::Decode(format!(
                            "открытие файла {}: {e}",
                            path.display()
                        )));
                    }
                };
                if offset > 0
                    && let Err(e) = file.seek(SeekFrom::Start(offset)).await
                {
                    return ChunkSend::Error(ApiError::Decode(format!(
                        "позиционирование файла {}: {e}",
                        path.display()
                    )));
                }
                let body = reqwest::Body::wrap_stream(progress_stream(
                    file,
                    len,
                    slots.clone(),
                    idx,
                    rt_for_body.clone(),
                    engine.speed_limiter(),
                ));
                match engine
                    .api
                    .upload_put_chunk(&href_now, offset, len, total, ranged, body)
                    .await
                {
                    Ok(code) => ChunkSend::Accepted(code),
                    Err(e) => ChunkSend::Error(e),
                }
            }
        };
        let action = tokio::select! {
            _ = rt.cancel.cancelled() => ChunkSend::Stopped,
            a = send => a,
        };
        match action {
            ChunkSend::Accepted(200..=202) => {
                chunk_failures = 0;
                if len == 0 {
                    empty_sent = true;
                } else {
                    offset += len;
                }
                set_file_progress(slot, rt, offset);
                continue 'upload;
            }
            ChunkSend::Accepted(code) => {
                return UploadOutcome::Failed(format!(
                    "загрузчик вернул неожиданный ответ HTTP {code}"
                ));
            }
            ChunkSend::Stopped => return UploadOutcome::Stopped,
            ChunkSend::Error(e) => {
                let stale = matches!(e.status(), Some(400 | 403 | 404 | 410 | 412));
                if stale {
                    // 412 Precondition Failed — неверный Content-Range при
                    // дозагрузке; 403/404/410 — ссылка устарела/недействительна;
                    // 400 — загрузчик отклонил сессию после оборванного PUT.
                    // Берём новую ссылку и начинаем файл с нуля.
                    link_restarts += 1;
                    set_file_progress(slot, rt, 0);
                    if link_restarts > max_link_restarts {
                        return UploadOutcome::Failed(format!(
                            "загрузка: {e} (ссылка на загрузку недействительна)"
                        ));
                    }
                    href = None;
                    offset = 0;
                    empty_sent = false;
                    chunk_failures = 0;
                    if sleep_cancel(rt, failure_delay(&e, cfg, link_restarts)).await {
                        return UploadOutcome::Stopped;
                    }
                    continue 'upload;
                }
                set_file_progress(slot, rt, offset);
                if e.is_retryable() {
                    chunk_failures += 1;
                    if chunk_failures >= max_attempts {
                        return UploadOutcome::Failed(format!(
                            "загрузка: {}",
                            explain_upload_error(&e)
                        ));
                    }
                    // После сетевой ошибки/таймаута одиночного PUT сессия
                    // загрузчика может остаться в невалидном состоянии и
                    // ответить 400 на повтор по старой ссылке — берём свежую.
                    if !ranged && e.status().is_none() {
                        href = None;
                    }
                    if sleep_cancel(rt, failure_delay(&e, cfg, chunk_failures)).await {
                        return UploadOutcome::Stopped;
                    }
                    continue 'upload;
                }
                return UploadOutcome::Failed(format!("загрузка: {}", explain_upload_error(&e)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upload_error_messages_are_russian() {
        let mk = |status: u16, code: &str| ApiError::Api {
            status,
            code: code.into(),
            message: "raw API text".into(),
            retry_after: None,
        };
        assert!(explain_upload_error(&mk(413, "FileTooLarge")).contains("тариф"));
        let quota = explain_upload_error(&mk(423, "UPLOAD_TRAFFIC_LIMIT_EXCEEDED"));
        assert!(quota.contains("месячный лимит загрузки"), "{quota}");
        assert!(quota.contains("UPLOAD_TRAFFIC_LIMIT_EXCEEDED"));
        assert!(explain_upload_error(&mk(507, "DiskFull")).contains("недостаточно места"));
        assert!(explain_upload_error(&mk(401, "Unauthorized")).contains("токен"));
        assert_eq!(
            explain_upload_error(&mk(500, "Internal")),
            "API Яндекс.Диска: 500 Internal — raw API text"
        );
    }

    #[test]
    fn space_check_warns_before_upload() {
        assert!(insufficient_space_message(100, 1000, 100).is_none());
        let msg = insufficient_space_message(1000, 1000, 950).expect("предупреждение");
        assert!(msg.contains("недостаточно места"), "{msg}");
        assert!(msg.contains("свободно"), "{msg}");
        assert!(insufficient_space_message(1000, 1000, 0).is_none());
    }
}
