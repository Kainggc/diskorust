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
//! 5. докачки у PUT нет: при ретрае счётчики файла сбрасываются и файл
//!    отправляется с нуля.

use crate::download::{backoff, sleep_cancel};
use crate::engine::{Engine, FileSlot, TaskRuntime, add_task_bytes};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;
use yd_core::FileStatus;

/// Размер чанка чтения файла при выгрузке.
const CHUNK_BYTES: usize = 256 * 1024;

/// Файл, найденный обходом локальных путей.
#[derive(Clone, Debug)]
pub struct LocalFile {
    /// Абсолютный локальный путь.
    pub local_abs: PathBuf,
    /// Путь на Диске (например `/backups/ролик/a.mp4`).
    pub remote_path: String,
    pub size: u64,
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
        let meta = std::fs::metadata(p).map_err(|e| format!("{}: {e}", p.display()))?;
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .ok_or_else(|| format!("у пути нет имени: {}", p.display()))?;
        if meta.is_file() {
            scan.files.push(LocalFile {
                local_abs: p.clone(),
                remote_path: join_remote(&root, &name),
                size: meta.len(),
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
    let rd = std::fs::read_dir(local).map_err(|e| format!("{}: {e}", local.display()))?;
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
        let ft = e
            .file_type()
            .map_err(|err| format!("{}: {err}", e.path().display()))?;
        let name = e.file_name().to_string_lossy().to_string();
        if ft.is_dir() {
            let r = join_remote(remote, &name);
            scan.dirs.push(r.clone());
            walk_dir(&e.path(), &r, scan, cancel)?;
        } else if ft.is_file() {
            let meta = e
                .metadata()
                .map_err(|err| format!("{}: {err}", e.path().display()))?;
            scan.files.push(LocalFile {
                local_abs: e.path(),
                remote_path: join_remote(remote, &name),
                size: meta.len(),
            });
        }
        // символические ссылки и прочее пропускаем
    }
    Ok(())
}

/// Поток тела файла с подсчётом отправленных байт в слот задачи.
fn progress_stream(
    file: tokio::fs::File,
    slots: Arc<Vec<FileSlot>>,
    idx: u32,
    rt: Arc<TaskRuntime>,
) -> impl futures::Stream<Item = std::io::Result<bytes::Bytes>> + Send + 'static {
    use tokio::io::AsyncReadExt;
    futures::stream::unfold(Some((file, vec![0u8; CHUNK_BYTES])), move |st| {
        let slots = slots.clone();
        let rt = rt.clone();
        async move {
            let (mut file, mut buf) = st?;
            match file.read(&mut buf).await {
                Ok(0) => None,
                Ok(n) => {
                    if let Some(slot) = slots.get(idx as usize) {
                        slot.bytes_done.fetch_add(n as u64, Ordering::Relaxed);
                    }
                    add_task_bytes(&rt, n as i64);
                    Some((Ok(bytes::Bytes::copy_from_slice(&buf[..n])), Some((file, buf))))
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

async fn upload_one(
    engine: &Arc<Engine>,
    rt: &Arc<TaskRuntime>,
    slots: &Arc<Vec<FileSlot>>,
    idx: u32,
    slot: &FileSlot,
) -> UploadOutcome {
    let cfg = &engine.config;
    let max_attempts = cfg.retries.max(1);
    let overwrite = rt.task_base().options.overwrite_uploads;
    let mut attempts: u32 = 0;

    'attempts: loop {
        if rt.cancel.is_cancelled() {
            return UploadOutcome::Stopped;
        }
        if attempts >= max_attempts {
            return UploadOutcome::Failed("не удалось выгрузить файл".into());
        }
        attempts += 1;
        slot.set_status(FileStatus::Uploading);
        slot.set_error(None);
        reset_file_progress(slot, rt);
        rt.begin_file(idx);

        // Папка назначения на Диске (идемпотентно: 409 «уже существует» — ок).
        if let Some(parent) = remote_parent(&slot.remote_path) {
            if let Err(e) = engine.api.create_folder(&parent).await {
                if e.is_retryable() && attempts < max_attempts {
                    if sleep_cancel(rt, backoff(cfg, attempts)).await {
                        return UploadOutcome::Stopped;
                    }
                    continue 'attempts;
                }
                return UploadOutcome::Failed(format!("папка {parent}: {e}"));
            }
        }

        // Свежая upload-ссылка на каждую попытку.
        let href = match engine.api.upload_href(&slot.remote_path, overwrite).await {
            Ok(l) => l.href,
            Err(e) => {
                if e.status() == Some(409) {
                    return UploadOutcome::Skipped;
                }
                if e.is_retryable() && attempts < max_attempts {
                    if sleep_cancel(rt, backoff(cfg, attempts)).await {
                        return UploadOutcome::Stopped;
                    }
                    continue 'attempts;
                }
                return UploadOutcome::Failed(format!("ссылка на загрузку: {e}"));
            }
        };

        let file = match tokio::fs::File::open(&slot.local_rel).await {
            Ok(f) => f,
            Err(e) => {
                return UploadOutcome::Failed(format!(
                    "открытие файла {}: {e}",
                    slot.local_rel.display()
                ));
            }
        };
        let body = reqwest::Body::wrap_stream(progress_stream(file, slots.clone(), idx, rt.clone()));
        match engine.api.upload_put(&href, slot.size, body).await {
            Ok(()) => {
                if let Some(slot) = slots.get(idx as usize) {
                    let sent = slot.bytes_done.swap(slot.size, Ordering::Relaxed);
                    add_task_bytes(rt, slot.size as i64 - sent as i64);
                }
                rt.end_file(idx);
                return UploadOutcome::Done;
            }
            Err(e) => {
                reset_file_progress(slot, rt);
                if e.is_retryable() && attempts < max_attempts {
                    if sleep_cancel(rt, backoff(cfg, attempts)).await {
                        return UploadOutcome::Stopped;
                    }
                    continue 'attempts;
                }
                return UploadOutcome::Failed(format!("загрузка: {e}"));
            }
        }
    }
}
