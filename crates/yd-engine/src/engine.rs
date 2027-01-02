//! Движок: реестр задач в памяти (атомарные счётчики), координаторы
//! загрузки/проверки, чекпоинты в redb, события для GUI/MCP.
//!
//! Оптимизации под большие объёмы (2 ТБ и сотни тысяч файлов):
//! - состояние файлов в памяти (`FileSlot` + атомики), без блокировки на каждом чанке;
//! - в базу пишутся только «грязные» файлы (in-flight и изменившие статус),
//!   а не весь список; задача сохраняется раз в секунду;
//! - один поток на файл, запись буфером 512 КБ, хэш считается инкрементально
//!   по ходу скачивания (докачка дохеширует только префикс `.part`);
//! - очередь отсортирована по размеру (крупные файлы стартуют первыми);
//! - события прогресса — 4 раза в секунду, не на каждый чанк.

use crate::download;
use crate::events::EngineEvent;
use crate::limits::{PathLocks, SpeedLimiter, TransferLimiter, TransferPermit};
use crate::queue::{QueueSnapshot, TaskQueue, TaskReservation, TaskSlot};
use crate::upload;
use crate::verify;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::broadcast;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;
use yd_api::{DiskClient, GoogleDriveClient, MailRuClient, PublicSource, detect_public_link};
use yd_core::{
    CoreError, CoreResult, FileEntry, FileStatus, HashAlgo, Store, Task, TaskId, TaskKind,
    TaskOptions, TaskSource, TaskStatus, fs_path, path_key,
};

/// Размер канала событий (при переполнении подписчик получает `Lagged`).
pub const EVENT_CHANNEL_CAPACITY: usize = 1024;

/// Интервал тика прогресса/чекпоинтов.
const TICK_INTERVAL: Duration = Duration::from_millis(250);
/// Интервал сохранения сводки задачи в базу.
const TASK_PERSIST_INTERVAL: Duration = Duration::from_secs(1);

/// Сколько задач скачивания/выгрузки работают одновременно по умолчанию;
/// остальные ждут в очереди (`Queued`). Настраивается `max_active_tasks`
/// (1..=MAX_ACTIVE_TASKS_MAX). Общий лимит передач файлов — настройка `concurrency`.
pub const MAX_ACTIVE_TASKS: usize = 2;
/// Верхняя граница настройки одновременно активных задач.
pub const MAX_ACTIVE_TASKS_MAX: usize = 8;
/// Сколько обходов публичных ссылок (листинг/метаданные) идёт одновременно:
/// задачи в очереди обходят ссылки сразу, но не более двух сразу — чтобы
/// пачка поставленных ссылок не устроила шквал запросов и 429.
pub const MAX_CONCURRENT_SCANS: usize = 2;

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Текущее время Unix, секунды (для расписания автопроверки).
pub fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Максимальный джиттер расписания автопроверки (секунды): ±10% от
/// интервала, но не больше 5 минут. Разносит проверки задач по времени,
/// чтобы они не стартовали все в одну секунду.
pub const AUTO_RESCAN_MAX_JITTER_SECS: i64 = 300;

/// Детерминированный джиттер в диапазоне `[-max_jitter, +max_jitter]`:
/// зависит от id задачи и seed (времени), новых зависимостей не требует.
fn auto_rescan_jitter_secs(task_id: &str, seed: i64, max_jitter: i64) -> i64 {
    if max_jitter <= 0 {
        return 0;
    }
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in task_id.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x100_0000_01b3);
    }
    for b in seed.to_le_bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x100_0000_01b3);
    }
    let span = (max_jitter as u64) * 2 + 1;
    (h % span) as i64 - max_jitter
}

/// Время следующей автопроверки (Unix, секунды): интервал + джиттер ±10%
/// (не больше 5 минут). Для больших папок, обход которых идёт дольше
/// половины интервала, добавляется адаптивная пауза: не чаще чем через
/// удвоенное время обхода, чтобы задача не сканировалась непрерывно.
pub(crate) fn auto_rescan_next_at(
    task_id: &str,
    now_sec: i64,
    interval_minutes: u32,
    scan_duration: Duration,
) -> i64 {
    let interval_secs = interval_minutes.max(1) as i64 * 60;
    let scan_ms = scan_duration.as_millis().min(i64::MAX as u128) as i64;
    let scan_secs = scan_ms.saturating_add(999) / 1000;
    let base = interval_secs.max(scan_secs.saturating_mul(2));
    let jitter_cap = (base / 10).min(AUTO_RESCAN_MAX_JITTER_SECS);
    let seed = now_sec ^ scan_secs.wrapping_mul(1_000_003);
    let jitter = auto_rescan_jitter_secs(task_id, seed, jitter_cap);
    now_sec + base + jitter
}

/// Настройки движка на запуск.
#[derive(Clone, Debug)]
pub struct EngineConfig {
    /// Сколько файлов качать/грузить одновременно (по умолчанию 16).
    pub concurrency: usize,
    pub verify_after_download: bool,
    pub keep_part_on_cancel: bool,
    /// Сколько попыток на файл (включая первую).
    pub retries: u32,
    /// База экспоненциальной задержки между попытками.
    pub retry_base_delay: Duration,
    /// Максимальная задержка между попытками.
    pub retry_max_delay: Duration,
    /// Размер чанка докачки при выгрузке (файлы больше — режутся на части
    /// с `Content-Range`); по умолчанию 16 МиБ.
    pub upload_chunk_bytes: u64,
    /// Общий лимит скорости скачивания/выгрузки, КБ/с (0 — без ограничения).
    pub speed_limit_kbps: u32,
    /// Сколько задач скачивания/выгрузки одновременно активны (по умолчанию 2).
    pub max_active_tasks: usize,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            concurrency: yd_core::settings::DEFAULT_CONCURRENCY,
            verify_after_download: true,
            keep_part_on_cancel: true,
            retries: 5,
            retry_base_delay: Duration::from_millis(1500),
            retry_max_delay: Duration::from_secs(30),
            upload_chunk_bytes: 16 * 1024 * 1024,
            speed_limit_kbps: 0,
            max_active_tasks: MAX_ACTIVE_TASKS,
        }
    }
}

impl From<&yd_core::AppSettings> for EngineConfig {
    fn from(s: &yd_core::AppSettings) -> Self {
        Self {
            concurrency: s.concurrency.max(1),
            verify_after_download: s.verify_after_download,
            keep_part_on_cancel: s.keep_part_on_cancel,
            speed_limit_kbps: s.speed_limit_kbps,
            max_active_tasks: s.max_active_tasks.clamp(1, MAX_ACTIVE_TASKS_MAX),
            ..Self::default()
        }
    }
}

/// Команды движку (от GUI, контрольного API, MCP).
#[derive(Clone, Debug)]
pub enum Command {
    /// Начать/поставить в очередь скачивание по публичной ссылке.
    StartDownload { task_id: TaskId },
    /// Продолжить паузную/прерванную задачу.
    Resume(TaskId),
    /// Пауза: отменить in-flight запросы, сохранить `.part` и прогресс.
    Pause(TaskId),
    /// Отмена задачи.
    Cancel(TaskId),
    /// Проверить хэши файлов задачи без сети (verify-only).
    VerifyOnly(TaskId),
    /// Удалить задачу из Store (файлы на диске не трогаем).
    Remove(TaskId),
    /// Выгрузка на Диск (этап 10).
    StartUpload { task_id: TaskId },
}

/// Итог проверки публичной ссылки на новые файлы.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RescanOutcome {
    /// Сколько новых файлов добавлено в задачу.
    pub added_files: u32,
    /// Всего файлов в задаче после проверки (включая пропущенные).
    pub total_files: u32,
}

// ---------- Коды статусов для атомиков ----------

fn task_status_to_u8(s: TaskStatus) -> u8 {
    match s {
        TaskStatus::Queued => 0,
        TaskStatus::Scanning => 1,
        TaskStatus::Running => 2,
        TaskStatus::Paused => 3,
        TaskStatus::Verifying => 4,
        TaskStatus::Completed => 5,
        TaskStatus::Failed => 6,
        TaskStatus::Canceled => 7,
    }
}

fn u8_to_task_status(v: u8) -> TaskStatus {
    match v {
        1 => TaskStatus::Scanning,
        2 => TaskStatus::Running,
        3 => TaskStatus::Paused,
        4 => TaskStatus::Verifying,
        5 => TaskStatus::Completed,
        6 => TaskStatus::Failed,
        7 => TaskStatus::Canceled,
        _ => TaskStatus::Queued,
    }
}

fn file_status_to_u8(s: FileStatus) -> u8 {
    match s {
        FileStatus::Pending => 0,
        FileStatus::Downloading => 1,
        FileStatus::Uploading => 2,
        FileStatus::Paused => 3,
        FileStatus::Verifying => 4,
        FileStatus::Done => 5,
        FileStatus::Failed => 6,
        FileStatus::Skipped => 7,
        FileStatus::AlreadyExists => 8,
    }
}

fn u8_to_file_status(v: u8) -> FileStatus {
    match v {
        1 => FileStatus::Downloading,
        2 => FileStatus::Uploading,
        3 => FileStatus::Paused,
        4 => FileStatus::Verifying,
        5 => FileStatus::Done,
        6 => FileStatus::Failed,
        7 => FileStatus::Skipped,
        8 => FileStatus::AlreadyExists,
        _ => FileStatus::Pending,
    }
}

// ---------- Файл (слот) ----------

/// Состояние одного файла задачи в памяти: метаданные неизменяемы,
/// прогресс и статус — атомики (воркеры обновляют без общей блокировки).
pub struct FileSlot {
    pub idx: u32,
    pub remote_path: String,
    pub local_rel: std::path::PathBuf,
    pub size: u64,
    pub md5: Option<String>,
    pub sha256: Option<String>,
    /// Хэш «mrCloud» Облака Mail.ru.
    pub mrcloud_hash: Option<String>,
    /// Время изменения локального файла на момент обхода (мс Unix).
    pub local_mtime_ms: Option<u64>,
    pub bytes_done: AtomicU64,
    pub status: AtomicU8,
    pub error: Mutex<Option<String>>,
}

impl FileSlot {
    pub fn from_entry(e: &FileEntry, force_status: Option<FileStatus>) -> Self {
        Self {
            idx: e.idx,
            remote_path: e.remote_path.clone(),
            local_rel: e.local_rel.clone(),
            size: e.size,
            md5: e.md5.clone(),
            sha256: e.sha256.clone(),
            mrcloud_hash: e.mrcloud_hash.clone(),
            local_mtime_ms: e.local_mtime_ms,
            bytes_done: AtomicU64::new(e.bytes_done),
            status: AtomicU8::new(file_status_to_u8(force_status.unwrap_or(e.status))),
            error: Mutex::new(e.error.clone()),
        }
    }

    /// Хэш для проверки: SHA-256 → MD5 → mrCloud (Mail.ru).
    pub fn best_hash(&self) -> Option<(HashAlgo, &str)> {
        if let Some(s) = self.sha256.as_deref() {
            return Some((HashAlgo::Sha256, s));
        }
        if let Some(s) = self.md5.as_deref() {
            return Some((HashAlgo::Md5, s));
        }
        if let Some(s) = self.mrcloud_hash.as_deref() {
            return Some((HashAlgo::MrCloud, s));
        }
        None
    }

    pub fn status(&self) -> FileStatus {
        u8_to_file_status(self.status.load(Ordering::Relaxed))
    }

    pub fn set_status(&self, s: FileStatus) {
        self.status.store(file_status_to_u8(s), Ordering::Relaxed);
    }

    pub fn error(&self) -> Option<String> {
        self.error.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn set_error(&self, e: Option<String>) {
        *self.error.lock().unwrap_or_else(|e| e.into_inner()) = e;
    }

    pub fn to_entry(&self, task_id: &str) -> FileEntry {
        FileEntry {
            task_id: task_id.to_string(),
            idx: self.idx,
            remote_path: self.remote_path.clone(),
            local_rel: self.local_rel.clone(),
            size: self.size,
            md5: self.md5.clone(),
            sha256: self.sha256.clone(),
            mrcloud_hash: self.mrcloud_hash.clone(),
            local_mtime_ms: self.local_mtime_ms,
            status: self.status(),
            bytes_done: self.bytes_done.load(Ordering::Relaxed),
            error: self.error(),
        }
    }
}

// ---------- Задача в памяти ----------

/// Причина остановки активной задачи.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StopReason {
    None = 0,
    Paused = 1,
    Canceled = 2,
}

impl StopReason {
    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Paused,
            2 => Self::Canceled,
            _ => Self::None,
        }
    }
}

/// Снимок-основа задачи: неизменяемые поля + атомарные счётчики.
pub struct TaskRuntime {
    pub(crate) task: Task,
    status: AtomicU8,
    pub(crate) total_files: AtomicU64,
    pub(crate) done_files: AtomicU64,
    pub(crate) total_bytes: AtomicU64,
    pub(crate) done_bytes: AtomicU64,
    /// Пропущенные файлы скачивания («не скачивать»): число и объём.
    pub(crate) skipped_files: AtomicU64,
    pub(crate) skipped_bytes: AtomicU64,
    pub(crate) error: Mutex<Option<String>>,
    /// Название задачи (переименование без пересоздания рантайма).
    title: Mutex<Option<String>>,
    /// Автопроверка новых файлов: вкл/выкл, интервал (мин), время следующей.
    auto_enabled: std::sync::atomic::AtomicBool,
    auto_interval: std::sync::atomic::AtomicU32,
    auto_next_at: std::sync::atomic::AtomicI64,
    /// Задачу удаляют из списка: в базу больше не пишем.
    removed: AtomicBool,
    /// Накопленное время активной передачи, мс (только статус Running).
    active_ms: AtomicU64,
    /// Начало текущей активной сессии (статус Running); `None` — не идёт.
    /// Время считается секундомером, а не тиками, — задержки тикера на
    /// записи чекпоинтов не влияют на среднюю скорость.
    active_since: Mutex<Option<Instant>>,
    /// Байты, реально переданные по сети (без старых `.part` на диске).
    active_bytes: AtomicU64,
    pub cancel: CancellationToken,
    /// Рантайм задачи полностью остановлен (`finish` вызван): удаление с
    /// файлами ждёт этого, чтобы не удалять файл, который ещё открыт воркером.
    pub(crate) done: CancellationToken,
    stop_reason: AtomicU8,
    pub slots: OnceLock<Arc<Vec<FileSlot>>>,
    touched: Mutex<Vec<u32>>,
    inflight: Mutex<Vec<u32>>,
    /// Кэш созданных папок на Диске (общий для всех воркеров выгрузки).
    pub(crate) folder_cache: upload::FolderCache,
}

impl TaskRuntime {
    fn new(task: &Task) -> Self {
        Self {
            task: task.clone(),
            status: AtomicU8::new(task_status_to_u8(task.status)),
            total_files: AtomicU64::new(task.total_files),
            done_files: AtomicU64::new(task.done_files),
            total_bytes: AtomicU64::new(task.total_bytes),
            done_bytes: AtomicU64::new(task.done_bytes),
            skipped_files: AtomicU64::new(task.skipped_files),
            skipped_bytes: AtomicU64::new(task.skipped_bytes),
            error: Mutex::new(task.error.clone()),
            title: Mutex::new(task.title.clone()),
            auto_enabled: std::sync::atomic::AtomicBool::new(task.auto_rescan_enabled),
            auto_interval: std::sync::atomic::AtomicU32::new(task.auto_rescan_interval_minutes),
            auto_next_at: std::sync::atomic::AtomicI64::new(task.auto_rescan_next_at.unwrap_or(0)),
            removed: AtomicBool::new(false),
            active_ms: AtomicU64::new(task.active_ms),
            active_since: Mutex::new(None),
            active_bytes: AtomicU64::new(task.active_bytes),
            cancel: CancellationToken::new(),
            done: CancellationToken::new(),
            stop_reason: AtomicU8::new(StopReason::None as u8),
            slots: OnceLock::new(),
            touched: Mutex::new(Vec::new()),
            inflight: Mutex::new(Vec::new()),
            folder_cache: upload::FolderCache::default(),
        }
    }

    pub fn task_id(&self) -> &str {
        &self.task.id
    }

    pub fn task_base(&self) -> &Task {
        &self.task
    }

    /// Сменить название задачи (пустое — вернуться к названию по умолчанию).
    pub fn set_title(&self, title: Option<String>) {
        *self.title.lock().unwrap_or_else(|e| e.into_inner()) = title;
    }

    pub fn status(&self) -> TaskStatus {
        u8_to_task_status(self.status.load(Ordering::Relaxed))
    }

    pub fn snapshot(&self) -> Task {
        let mut t = self.task.clone();
        t.title = self.title.lock().unwrap_or_else(|e| e.into_inner()).clone();
        t.status = self.status();
        t.total_files = self.total_files.load(Ordering::Relaxed);
        t.done_files = self.done_files.load(Ordering::Relaxed);
        t.total_bytes = self.total_bytes.load(Ordering::Relaxed);
        t.done_bytes = self.done_bytes.load(Ordering::Relaxed);
        t.skipped_files = self.skipped_files.load(Ordering::Relaxed);
        t.skipped_bytes = self.skipped_bytes.load(Ordering::Relaxed);
        t.error = self.error.lock().unwrap_or_else(|e| e.into_inner()).clone();
        t.auto_rescan_enabled = self.auto_enabled.load(Ordering::Relaxed);
        t.auto_rescan_interval_minutes = self.auto_interval.load(Ordering::Relaxed);
        let next = self.auto_next_at.load(Ordering::Relaxed);
        t.auto_rescan_next_at = if next > 0 { Some(next) } else { None };
        t.active_ms = self.active_ms_now();
        t.active_bytes = self.active_bytes.load(Ordering::Relaxed);
        t.updated_at = now_ms();
        t
    }

    /// Запустить секундомер активного времени (переход в Running).
    fn start_active_timer(&self) {
        let mut g = self.active_since.lock().unwrap_or_else(|e| e.into_inner());
        if g.is_none() {
            *g = Some(Instant::now());
        }
    }

    /// Остановить секундомер и начислить прошедшее время в `active_ms`.
    fn stop_active_timer(&self) {
        let mut g = self.active_since.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(since) = g.take() {
            let dt_ms = crate::engine::active_gap_ms(since.elapsed());
            if dt_ms > 0 {
                self.active_ms.fetch_add(dt_ms, Ordering::Relaxed);
            }
        }
    }

    /// Периодическая фиксация времени (раз в 250 мс): накапливаем дельту и
    /// сдвигаем точку отсчёта, чтобы сон/зависание (>30 с) не засчитались.
    fn sample_active_timer(&self) {
        let mut g = self.active_since.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(since) = *g {
            let now = Instant::now();
            let dt_ms = crate::engine::active_gap_ms(now.duration_since(since));
            *g = Some(now);
            if dt_ms > 0 {
                self.active_ms.fetch_add(dt_ms, Ordering::Relaxed);
            }
        }
    }

    /// Активное время прямо сейчас: накопленное + текущая сессия (если идёт).
    fn active_ms_now(&self) -> u64 {
        let base = self.active_ms.load(Ordering::Relaxed);
        let g = self.active_since.lock().unwrap_or_else(|e| e.into_inner());
        match *g {
            Some(since) => base.saturating_add(crate::engine::active_gap_ms(since.elapsed())),
            None => base,
        }
    }

    fn request_pause(&self) {
        self.stop_active_timer();
        self.stop_reason
            .store(StopReason::Paused as u8, Ordering::Relaxed);
        self.cancel.cancel();
    }

    fn request_cancel(&self) {
        self.stop_active_timer();
        self.stop_reason
            .store(StopReason::Canceled as u8, Ordering::Relaxed);
        self.cancel.cancel();
    }

    /// Задачу удаляют из списка: останавливаем воркеры и запрещаем запись в Store.
    fn request_remove(&self) {
        self.removed.store(true, Ordering::Relaxed);
        self.request_cancel();
    }

    fn is_removed(&self) -> bool {
        self.removed.load(Ordering::Relaxed)
    }

    fn stop_reason(&self) -> StopReason {
        let r = StopReason::from_u8(self.stop_reason.load(Ordering::Relaxed));
        if r == StopReason::None && self.cancel.is_cancelled() {
            StopReason::Paused
        } else {
            r
        }
    }

    /// Отметить файл как изменившийся (статус/ошибка) — попадёт в ближайший чекпоинт.
    pub fn touch(&self, idx: u32) {
        let mut t = self.touched.lock().unwrap_or_else(|e| e.into_inner());
        t.push(idx);
    }

    /// Файл начал качаться: учитываем его байты на каждом чекпоинте.
    pub fn begin_file(&self, idx: u32) {
        let mut inf = self.inflight.lock().unwrap_or_else(|e| e.into_inner());
        if !inf.contains(&idx) {
            inf.push(idx);
        }
        drop(inf);
        let mut t = self.touched.lock().unwrap_or_else(|e| e.into_inner());
        t.push(idx);
    }

    /// Файл завершил работу (готов/ошибка/пауза).
    pub fn end_file(&self, idx: u32) {
        let mut inf = self.inflight.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(pos) = inf.iter().position(|x| *x == idx) {
            inf.remove(pos);
        }
        drop(inf);
        let mut t = self.touched.lock().unwrap_or_else(|e| e.into_inner());
        t.push(idx);
    }

    /// Грязные файлы для чекпоинта: изменившиеся + все in-flight.
    fn drain_dirty(&self) -> Vec<u32> {
        let mut all: Vec<u32> = {
            let mut t = self.touched.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::take(&mut *t)
        };
        {
            let inf = self.inflight.lock().unwrap_or_else(|e| e.into_inner());
            all.extend(inf.iter().copied());
        }
        all.sort_unstable();
        all.dedup();
        all
    }
}

/// Прибавить (или вычесть) байты к счётчику задачи без ухода в минус.
pub fn add_task_bytes(rt: &TaskRuntime, delta: i64) {
    let _ = rt
        .done_bytes
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
            Some(if delta >= 0 {
                v.saturating_add(delta as u64)
            } else {
                v.saturating_sub(delta.unsigned_abs())
            })
        });
}

/// Учесть байты, реально переданные по сети (для средней скорости).
/// Вызывается только при чтении чанка из ответа/отправке тела, не при
/// докачке уже лежащего на диске `.part`.
pub fn add_task_active_bytes(rt: &TaskRuntime, n: u64) {
    rt.active_bytes.fetch_add(n, Ordering::Relaxed);
}

/// Итог выполнения задачи.
enum RunOutcome {
    Completed,
    Failed(String),
    Paused,
    Canceled,
}

/// Итог обхода публичной ссылки (фаза 1 скачивания).
enum ScanPhaseOutcome {
    Ready,
    Stopped,
    Failed(String),
}

// ---------- Движок ----------

/// Движок загрузок/выгрузки. Владелец — процесс приложения (GUI).
pub struct Engine {
    pub(crate) config: EngineConfig,
    /// Текущее число одновременных загрузок по умолчанию (настройка меняется
    /// на лету; задача берёт значение при старте/возобновлении).
    default_concurrency: std::sync::atomic::AtomicUsize,
    /// Глобальный лимит одновременных передач файлов (общий для всех задач).
    transfer: TransferLimiter,
    /// Глобальный ограничитель скорости (общий для всех передач).
    speed: Arc<SpeedLimiter>,
    /// Блокировки локальных путей (две задачи не пишут один файл/`.part`).
    path_locks: PathLocks,
    /// Явная очередь активных задач: не больше `max_active_tasks` одновременно,
    /// порядок ожидания хранится в `TaskQueue` (позиции, перестановка, запуск сейчас).
    queue: Arc<TaskQueue>,
    pub(crate) store: Arc<Store>,
    pub(crate) api: DiskClient,
    pub(crate) mailru: MailRuClient,
    pub(crate) google: GoogleDriveClient,
    tasks: RwLock<HashMap<TaskId, Arc<TaskRuntime>>>,
    /// Задачи, для которых сейчас идёт проверка новых файлов (защита от
    /// одновременных перепроверок одной задачи).
    rescanning: Mutex<HashSet<String>>,
    /// Сериализует запись результатов обхода в Store с удалением задачи:
    /// remove не должен вставить запись после того, как обход уже дописал
    /// список файлов (удалённая задача не воскресает в базе).
    scan_commit: Mutex<()>,
    /// Ограничитель одновременных обходов публичных ссылок (листинг/метаданные).
    scan_slots: Arc<Semaphore>,
    events: broadcast::Sender<EngineEvent>,
}

impl Engine {
    pub fn new(store: Arc<Store>, api: DiskClient, config: EngineConfig) -> Self {
        Self::with_clients(store, api, MailRuClient::new(), config)
    }

    /// Движок с явными клиентами (Облако Mail.ru — со своим базовым адресом,
    /// например на мок-сервер в тестах). Google Диск — с настройками по умолчанию.
    pub fn with_clients(
        store: Arc<Store>,
        api: DiskClient,
        mailru: MailRuClient,
        config: EngineConfig,
    ) -> Self {
        Self::with_providers(store, api, mailru, GoogleDriveClient::new(), config)
    }

    /// Движок со всеми клиентами провайдеров (Mail.ru и Google Диск — со
    /// своими базовыми адресами для тестов/моков).
    pub fn with_providers(
        store: Arc<Store>,
        api: DiskClient,
        mailru: MailRuClient,
        google: GoogleDriveClient,
        config: EngineConfig,
    ) -> Self {
        let (events, _) = broadcast::channel(EVENT_CHANNEL_CAPACITY);
        let limit = config.concurrency.max(1);
        let speed_limit_kbps = config.speed_limit_kbps;
        let max_active = config.max_active_tasks.max(1);
        let default_concurrency = std::sync::atomic::AtomicUsize::new(limit);
        Self {
            config,
            default_concurrency,
            transfer: TransferLimiter::new(limit),
            speed: Arc::new(SpeedLimiter::new(speed_limit_kbps)),
            path_locks: PathLocks::new(),
            queue: TaskQueue::new(max_active),
            store,
            api,
            mailru,
            google,
            tasks: RwLock::new(HashMap::new()),
            rescanning: Mutex::new(HashSet::new()),
            scan_commit: Mutex::new(()),
            scan_slots: Arc::new(Semaphore::new(MAX_CONCURRENT_SCANS)),
            events,
        }
    }

    pub fn config(&self) -> &EngineConfig {
        &self.config
    }

    /// Текущее число одновременных загрузок по умолчанию.
    pub fn concurrency(&self) -> usize {
        self.default_concurrency
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Задать общий лимит одновременных передач файлов (действует сразу на
    /// все задачи, включая идущие: новые передачи берут уже новый лимит).
    pub fn set_concurrency(&self, n: usize) {
        let n = n.max(1);
        self.default_concurrency
            .store(n, std::sync::atomic::Ordering::Relaxed);
        self.transfer.set_limit(n);
    }

    /// Задать общий лимит скорости скачивания/выгрузки, КБ/с (0 — без лимита).
    pub fn set_speed_limit_kbps(&self, kbps: u32) {
        self.speed.set_kbps(kbps);
    }

    /// Подождать, пока глобальный лимит скорости пропустит `bytes` байт.
    /// `false` — задача отменена/поставлена на паузу.
    pub(crate) async fn throttle(&self, bytes: u64, cancel: &CancellationToken) -> bool {
        self.speed.throttle(bytes, cancel).await
    }

    pub(crate) fn speed_limiter(&self) -> Arc<SpeedLimiter> {
        self.speed.clone()
    }

    /// Взять разрешение на передачу файла (общий лимит для всех задач).
    pub(crate) async fn acquire_transfer(
        &self,
        cancel: &CancellationToken,
    ) -> Option<TransferPermit<'_>> {
        self.transfer.acquire(cancel).await
    }

    /// Блокировка локального пути: две задачи не пишут одновременно один файл.
    pub(crate) fn path_lock(&self, path: &std::path::Path) -> Arc<tokio::sync::Mutex<()>> {
        self.path_locks.lock_for(path)
    }

    /// Занять слот активной задачи (явная очередь: позиция, перестановка).
    async fn acquire_task_slot(self: &Arc<Self>, rt: &TaskRuntime) -> Option<TaskSlot> {
        self.queue
            .acquire(rt.task_id(), &rt.cancel, self.events.clone())
            .await
    }

    /// Зарегистрировать задачу в очереди (билет), но не ждать слот: можно
    /// сначала выполнить обход ссылки, оставаясь в очереди на своём месте.
    fn reserve_task_slot(self: &Arc<Self>, rt: &TaskRuntime) -> Option<TaskReservation> {
        self.queue
            .reserve(rt.task_id(), &rt.cancel, self.events.clone())
    }

    /// Максимум одновременно активных задач.
    pub fn max_active_tasks(&self) -> usize {
        self.queue.limit()
    }

    /// Задать максимум одновременно активных задач (1..=8); действует сразу:
    /// при повышении лимита ожидающие сразу занимают освободившиеся слоты,
    /// при понижении активные задачи не прерываются.
    pub fn set_max_active_tasks(&self, n: usize) {
        let changed = self.queue.set_limit(n.clamp(1, MAX_ACTIVE_TASKS_MAX));
        self.emit_task_changes(&changed);
    }

    /// Снимок очереди: лимит, активные и ожидающие задачи (в порядке запуска).
    pub fn queue_snapshot(&self) -> QueueSnapshot {
        self.queue.snapshot()
    }

    /// Позиция ожидающей задачи в очереди (1 — следующая на запуск).
    pub fn queue_position(&self, task_id: &str) -> Option<usize> {
        self.queue.position(task_id)
    }

    /// Перенести ожидающую задачу в начало очереди.
    pub fn queue_promote(&self, task_id: &str) -> CoreResult<bool> {
        let moved = self.queue.promote(task_id);
        if moved {
            let snap = self.queue.snapshot();
            let mut ids = snap.waiting;
            ids.extend(snap.active);
            self.emit_task_changes(&ids);
        }
        Ok(moved)
    }

    /// Запустить ожидающую задачу немедленно. Если все слоты заняты,
    /// приостанавливает активную задачу (`preempt_task_id` или последнюю
    /// получившую слот) и ставит выбранную первой на очередь. Возвращает id
    /// приостановленной задачи (None — слот был свободен).
    pub fn start_now(
        &self,
        task_id: &str,
        preempt_task_id: Option<&str>,
    ) -> CoreResult<Option<String>> {
        let snap = self.queue.snapshot();
        if snap.active.iter().any(|id| id == task_id) {
            return Ok(None);
        }
        if !snap.waiting.iter().any(|id| id == task_id) {
            return Err(CoreError::InvalidInput("задача не в очереди".into()));
        }
        // Сначала в начало очереди, затем пытаемся выдать свободные слоты.
        self.queue.promote(task_id);
        let started = self.queue.pump();
        if started.iter().any(|id| id == task_id) {
            let snap = self.queue.snapshot();
            let mut ids = snap.waiting;
            ids.extend(snap.active);
            self.emit_task_changes(&ids);
            return Ok(None);
        }
        let preempt = match preempt_task_id {
            Some(pid) => {
                if pid == task_id {
                    return Err(CoreError::InvalidInput(
                        "нельзя приостановить саму запускаемую задачу".into(),
                    ));
                }
                if !snap.active.iter().any(|id| id == pid) {
                    return Err(CoreError::InvalidInput(
                        "выбранная для приостановки задача не активна".into(),
                    ));
                }
                pid.to_string()
            }
            None => snap.active.last().cloned().ok_or_else(|| {
                CoreError::InvalidInput("нет активной задачи для приостановки".into())
            })?,
        };
        self.pause(&preempt)?;
        let snap = self.queue.snapshot();
        let mut ids = snap.waiting;
        ids.extend(snap.active);
        self.emit_task_changes(&ids);
        Ok(Some(preempt))
    }

    /// Поставить на паузу все активные и ожидающие задачи; вернуть сколько
    /// затронуто. Ожидающие паузятся первыми, чтобы не стартовать слоты.
    pub fn pause_all(&self) -> CoreResult<u32> {
        let tasks = self.store.list_tasks()?;
        let mut targets: Vec<(bool, String)> = tasks
            .iter()
            .filter_map(|t| {
                let status = self
                    .runtime(&t.id)
                    .map(|rt| rt.status())
                    .unwrap_or(t.status);
                if status == TaskStatus::Queued || status.is_active() {
                    Some((status == TaskStatus::Queued, t.id.clone()))
                } else {
                    None
                }
            })
            .collect();
        // Ожидающие — первыми (true < false), чтобы активные не успели
        // поднять новую задачу из очереди во время паузы.
        targets.sort_by_key(|(waiting, _)| !*waiting);
        let mut n = 0u32;
        for (_, id) in targets {
            if self.pause(&id).is_ok() {
                n += 1;
            }
        }
        Ok(n)
    }

    /// Продолжить все задачи на паузе (в порядке создания, старые первыми).
    pub async fn resume_all(self: &Arc<Self>) -> CoreResult<u32> {
        let mut tasks = self.store.list_tasks()?;
        tasks.reverse();
        let mut n = 0u32;
        for t in tasks {
            if t.status != TaskStatus::Paused {
                continue;
            }
            if self.start_dispatch(&t.id).await.is_ok() {
                n += 1;
            }
        }
        Ok(n)
    }

    fn emit_task_changes(&self, ids: &[String]) {
        for id in ids {
            self.emit(EngineEvent::TaskChanged {
                task_id: id.clone(),
            });
        }
    }

    pub fn api(&self) -> &DiskClient {
        &self.api
    }

    /// Клиент публичного API Облака Mail.ru.
    pub fn mailru(&self) -> &MailRuClient {
        &self.mailru
    }

    /// Клиент Google Drive API (публичные ссылки, API-ключ пользователя).
    pub fn google(&self) -> &GoogleDriveClient {
        &self.google
    }

    pub fn store(&self) -> &Arc<Store> {
        &self.store
    }

    /// Подписка на события (для GUI/моста).
    pub fn subscribe(&self) -> broadcast::Receiver<EngineEvent> {
        self.events.subscribe()
    }

    pub fn emit(&self, event: EngineEvent) {
        let _ = self.events.send(event);
    }

    fn runtime(&self, id: &str) -> Option<Arc<TaskRuntime>> {
        self.tasks
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
            .cloned()
    }

    /// Статус задачи: из памяти, если она активна, иначе из Store.
    pub fn status_of(&self, id: &str) -> Option<TaskStatus> {
        if let Some(rt) = self.runtime(id) {
            return Some(rt.status());
        }
        self.store.get_task(id).ok().flatten().map(|t| t.status)
    }

    /// Снимок задачи (память или Store).
    pub fn snapshot_task(&self, id: &str) -> CoreResult<Option<Task>> {
        if let Some(rt) = self.runtime(id) {
            return Ok(Some(rt.snapshot()));
        }
        self.store.get_task(id)
    }

    /// Переименовать задачу (пустое имя — вернуть название по умолчанию).
    pub fn rename_task(&self, id: &str, title: Option<String>) -> CoreResult<Task> {
        let clean = title
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        if let Some(rt) = self.runtime(id) {
            rt.set_title(clean);
            let snap = rt.snapshot();
            self.store.upsert_task(&snap)?;
            return Ok(snap);
        }
        let Some(mut t) = self.store.get_task(id)? else {
            return Err(CoreError::NotFound(format!("задача {id}")));
        };
        t.title = clean;
        t.updated_at = now_ms();
        self.store.upsert_task(&t)?;
        Ok(t)
    }

    /// Список файлов задачи (память или Store).
    pub fn snapshot_files(&self, id: &str) -> CoreResult<Vec<FileEntry>> {
        if let Some(rt) = self.runtime(id)
            && let Some(slots) = rt.slots.get()
        {
            return Ok(slots.iter().map(|s| s.to_entry(id)).collect());
        }
        self.store.list_files(id)
    }

    /// Число файлов задачи (без чтения самих записей: активная — из слотов,
    /// иначе — подсчёт ключей диапазона в Store).
    pub fn files_total(&self, id: &str) -> CoreResult<u32> {
        if let Some(rt) = self.runtime(id)
            && let Some(slots) = rt.slots.get()
        {
            return Ok(slots.len() as u32);
        }
        self.store.files_count(id)
    }

    /// Окно файлов задачи `offset..offset+limit` и общее число файлов.
    /// Для 100-тысячных списков читает и разбирает только окно.
    pub fn files_page(
        &self,
        id: &str,
        offset: u32,
        limit: u32,
    ) -> CoreResult<(Vec<FileEntry>, u32)> {
        if let Some(rt) = self.runtime(id)
            && let Some(slots) = rt.slots.get()
        {
            let total = slots.len() as u32;
            let files = slots
                .iter()
                .skip(offset as usize)
                .take(limit as usize)
                .map(|s| s.to_entry(id))
                .collect();
            return Ok((files, total));
        }
        let total = self.store.files_count(id)?;
        let files = self.store.files_page(id, offset, limit)?;
        Ok((files, total))
    }

    /// Разовый пересчёт счётчиков пропущенных файлов (`skipped_files`/
    /// `skipped_bytes`) для задач, сохранённых до появления этих полей.
    /// Возвращает `true`, если задача обновлена.
    pub fn repair_skipped_counters(&self, task_id: &str) -> CoreResult<bool> {
        let Some(task) = self.store.get_task(task_id)? else {
            return Ok(false);
        };
        if task.kind != TaskKind::Download || self.runtime(task_id).is_some() {
            return Ok(false);
        }
        let files = self.store.list_files(task_id)?;
        let sf = files
            .iter()
            .filter(|f| f.status == FileStatus::Skipped)
            .count() as u64;
        let sb: u64 = files
            .iter()
            .filter(|f| f.status == FileStatus::Skipped)
            .map(|f| f.size)
            .sum();
        let live: Vec<&FileEntry> = files
            .iter()
            .filter(|f| f.status != FileStatus::Skipped)
            .collect();
        let tf = live.len() as u64;
        let tb: u64 = live.iter().map(|f| f.size).sum();
        if sf == task.skipped_files
            && sb == task.skipped_bytes
            && tf == task.total_files
            && tb == task.total_bytes
        {
            return Ok(false);
        }
        let mut t = task;
        t.skipped_files = sf;
        t.skipped_bytes = sb;
        t.total_files = tf;
        t.total_bytes = tb;
        t.updated_at = now_ms();
        self.store.upsert_task(&t)?;
        Ok(true)
    }

    /// Вернуть к скачиванию все пропущенные файлы задачи («Все»).
    pub fn unskip_all_files(&self, task_id: &str) -> CoreResult<()> {
        let indices: Vec<u32> = self
            .snapshot_files(task_id)?
            .into_iter()
            .filter(|f| f.status == FileStatus::Skipped)
            .map(|f| f.idx)
            .collect();
        if indices.is_empty() {
            return Ok(());
        }
        self.set_files_skipped(task_id, &indices, false)
    }

    // ---------- Создание задачи ----------

    /// Создать задачу загрузки по публичной ссылке (без запуска).
    pub fn create_download_task(
        &self,
        url: &str,
        dest_dir: std::path::PathBuf,
        mut options: TaskOptions,
    ) -> CoreResult<TaskId> {
        let public_key = match detect_public_link(url) {
            Ok(PublicSource::Yandex { key }) => key,
            Ok(PublicSource::MailRu { weblink }) => weblink,
            Ok(PublicSource::GoogleDrive { file_id }) => file_id,
            Err(e) => {
                return Err(CoreError::InvalidInput(format!(
                    "ссылка не распознана: {e}"
                )));
            }
        };
        if options.verify {
            options.verify = true;
        }
        let id = uuid::Uuid::new_v4().to_string();
        let now = now_ms();
        let task = Task {
            id: id.clone(),
            kind: TaskKind::Download,
            status: TaskStatus::Queued,
            source: TaskSource::PublicLink {
                url: url.to_string(),
                public_key,
            },
            title: None,
            dest_dir,
            total_files: 0,
            done_files: 0,
            total_bytes: 0,
            done_bytes: 0,
            skipped_files: 0,
            skipped_bytes: 0,
            error: None,
            created_at: now,
            updated_at: now,
            options,
            auto_rescan_enabled: false,
            auto_rescan_interval_minutes: yd_core::AUTO_RESCAN_DEFAULT_MINUTES,
            auto_rescan_next_at: None,
            active_ms: 0,
            active_bytes: 0,
        };
        self.store.upsert_task(&task)?;
        Ok(id)
    }

    /// Создать задачу и сразу запустить скачивание.
    pub async fn download_now(
        self: &Arc<Self>,
        url: &str,
        dest_dir: std::path::PathBuf,
        options: TaskOptions,
    ) -> CoreResult<TaskId> {
        let id = self.create_download_task(url, dest_dir, options)?;
        self.handle(Command::StartDownload {
            task_id: id.clone(),
        })
        .await?;
        Ok(id)
    }

    /// Проверить публичную ссылку задачи на новые файлы и докачать их.
    ///
    /// Старые записи файлов (в т.ч. `Done`/`Skipped`) не трогаются и заново
    /// не качаются: новые файлы добавляются в конец списка с `Pending` и
    /// уникальными локальными именами; после этого задача запускается/докачивается.
    /// Для активной задачи и не-скачивания — ошибка; ошибка сети оставляет
    /// задачу как была. Возвращает число добавленных и всего файлов.
    pub async fn rescan_download(self: &Arc<Self>, task_id: &str) -> CoreResult<RescanOutcome> {
        {
            let mut guard = self.rescanning.lock().unwrap_or_else(|e| e.into_inner());
            if !guard.insert(task_id.to_string()) {
                return Err(CoreError::InvalidInput(
                    "проверка новых файлов для этой задачи уже идёт".into(),
                ));
            }
        }
        let scan_started = Instant::now();
        let res = self.rescan_download_inner(task_id).await;
        let scan_duration = scan_started.elapsed();
        self.rescanning
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(task_id);
        // Пересчитываем и после ошибки: иначе при долгом неудачном обходе
        // next_at остаётся в прошлом и следующий тик сразу повторит попытку.
        self.reschedule_auto_after_rescan(task_id, scan_duration);
        res
    }

    /// Запланировать следующую автопроверку после обхода (ручного или
    /// автоматического), если для задачи она включена.
    fn reschedule_auto_after_rescan(&self, task_id: &str, scan_duration: Duration) {
        let Some(task) = self.store.get_task(task_id).ok().flatten() else {
            return;
        };
        if !task.auto_rescan_enabled {
            return;
        }
        let interval = task
            .auto_rescan_interval_minutes
            .clamp(
                yd_core::AUTO_RESCAN_MIN_MINUTES,
                yd_core::AUTO_RESCAN_MAX_MINUTES,
            )
            .max(1);
        let next = auto_rescan_next_at(task_id, now_unix_secs(), interval, scan_duration);
        if let Err(e) = self.persist_task_auto(task_id, true, interval, Some(next)) {
            tracing::warn!(task = %task_id, error = %e, "не удалось перенести следующую автопроверку");
        }
    }

    /// Сохранить параметры автопроверки в Store и обновить рантайм (если он
    /// есть), чтобы фоновые snapshot-записи не затёрли изменения.
    fn persist_task_auto(
        &self,
        task_id: &str,
        enabled: bool,
        interval: u32,
        next_at: Option<i64>,
    ) -> CoreResult<Task> {
        let updated = if let Some(rt) = self.runtime(task_id) {
            rt.auto_enabled.store(enabled, Ordering::Relaxed);
            rt.auto_interval.store(interval, Ordering::Relaxed);
            rt.auto_next_at
                .store(next_at.unwrap_or(0), Ordering::Relaxed);
            let snap = rt.snapshot();
            self.store.upsert_task(&snap)?;
            snap
        } else {
            let mut t = self
                .store
                .get_task(task_id)?
                .ok_or_else(|| CoreError::NotFound(format!("задача {task_id}")))?;
            t.auto_rescan_enabled = enabled;
            t.auto_rescan_interval_minutes = interval;
            t.auto_rescan_next_at = next_at;
            t.updated_at = now_ms();
            self.store.upsert_task(&t)?;
            t
        };
        self.emit(EngineEvent::TaskChanged {
            task_id: task_id.to_string(),
        });
        Ok(updated)
    }

    /// Включить/выключить автопроверку новых файлов для задачи скачивания по
    /// публичной ссылке. `interval_minutes = None` — оставить текущий интервал.
    pub fn set_auto_rescan(
        &self,
        task_id: &str,
        enabled: bool,
        interval_minutes: Option<u32>,
    ) -> CoreResult<Task> {
        let task = self
            .store
            .get_task(task_id)?
            .ok_or_else(|| CoreError::NotFound(format!("задача {task_id}")))?;
        if task.kind != TaskKind::Download || !matches!(task.source, TaskSource::PublicLink { .. })
        {
            return Err(CoreError::InvalidInput(
                "автопроверка доступна только для скачивания по публичной ссылке".into(),
            ));
        }
        if task.status == TaskStatus::Canceled {
            return Err(CoreError::InvalidInput(
                "для отменённой задачи автопроверку включить нельзя".into(),
            ));
        }
        let interval = interval_minutes.unwrap_or_else(|| {
            let cur = task.auto_rescan_interval_minutes;
            if cur == 0 {
                yd_core::AUTO_RESCAN_DEFAULT_MINUTES
            } else {
                cur
            }
        });
        if !(yd_core::AUTO_RESCAN_MIN_MINUTES..=yd_core::AUTO_RESCAN_MAX_MINUTES)
            .contains(&interval)
        {
            return Err(CoreError::InvalidInput(format!(
                "интервал автопроверки: от {} до {} минут",
                yd_core::AUTO_RESCAN_MIN_MINUTES,
                yd_core::AUTO_RESCAN_MAX_MINUTES
            )));
        }
        let next_at = if enabled {
            Some(auto_rescan_next_at(
                task_id,
                now_unix_secs(),
                interval,
                Duration::ZERO,
            ))
        } else {
            None
        };
        self.persist_task_auto(task_id, enabled, interval, next_at)
    }

    /// Тик планировщика автопроверки: находит включённые задачи, у которых
    /// наступило время следующей проверки, переносит `next_at` и запускает
    /// обход в фоне. Возвращает id задач, для которых проверка запущена.
    pub fn auto_rescan_tick(self: &Arc<Self>, now_sec: i64) -> CoreResult<Vec<String>> {
        let tasks = self.store.list_tasks()?;
        let mut claimed = Vec::new();
        for t in tasks {
            if !t.auto_rescan_enabled
                || t.kind != TaskKind::Download
                || !matches!(t.source, TaskSource::PublicLink { .. })
                || t.status == TaskStatus::Canceled
            {
                continue;
            }
            let due = t.auto_rescan_next_at.map(|n| n <= now_sec).unwrap_or(true);
            if !due {
                continue;
            }
            {
                let guard = self.rescanning.lock().unwrap_or_else(|e| e.into_inner());
                if guard.contains(&t.id) {
                    continue;
                }
            }
            let interval = t
                .auto_rescan_interval_minutes
                .clamp(
                    yd_core::AUTO_RESCAN_MIN_MINUTES,
                    yd_core::AUTO_RESCAN_MAX_MINUTES,
                )
                .max(1);
            let next = auto_rescan_next_at(&t.id, now_sec, interval, Duration::ZERO);
            if self
                .persist_task_auto(&t.id, true, interval, Some(next))
                .is_err()
            {
                continue;
            }
            claimed.push(t.id.clone());
            let eng = self.clone();
            let id = t.id.clone();
            tokio::spawn(async move {
                match eng.rescan_download(&id).await {
                    Ok(o) => tracing::info!(
                        task = %id,
                        added = o.added_files,
                        "автопроверка новых файлов завершена"
                    ),
                    Err(e) => {
                        tracing::warn!(task = %id, error = %e, "автопроверка новых файлов: ошибка")
                    }
                }
            });
        }
        Ok(claimed)
    }

    async fn rescan_download_inner(self: &Arc<Self>, task_id: &str) -> CoreResult<RescanOutcome> {
        let task = self
            .store
            .get_task(task_id)?
            .ok_or_else(|| CoreError::NotFound(format!("задача {task_id}")))?;
        if task.kind != TaskKind::Download {
            return Err(CoreError::InvalidInput(
                "проверять новые файлы можно только у задачи скачивания".into(),
            ));
        }
        if !matches!(task.source, TaskSource::PublicLink { .. }) {
            return Err(CoreError::InvalidInput(
                "проверять новые файлы можно только у публичной ссылки".into(),
            ));
        }
        if task.status == TaskStatus::Canceled {
            return Err(CoreError::InvalidInput(
                "отменённую задачу нельзя перепроверить".into(),
            ));
        }
        // Активную задачу на время обхода приостанавливаем (`.part` и
        // прогресс сохраняются), а после проверки продолжаем — вместе с
        // новыми файлами. Если задача просто стоит в очереди/допаузивается,
        // ждём, пока рантайм завершится.
        let mut resume_after = false;
        if let Some(rt) = self.runtime(task_id) {
            let st = rt.status();
            resume_after = matches!(
                st,
                TaskStatus::Queued
                    | TaskStatus::Scanning
                    | TaskStatus::Running
                    | TaskStatus::Verifying
            );
            if resume_after {
                let _ = self.pause(task_id);
            }
            for _ in 0..600 {
                if self.runtime(task_id).is_none() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            if self.runtime(task_id).is_some() {
                if resume_after {
                    let id = task_id.to_string();
                    let _ = self.start_download(&id).await;
                }
                return Err(CoreError::InvalidInput(
                    "не удалось приостановить задачу для проверки — попробуйте ещё раз".into(),
                ));
            }
        } else if task.status.is_active() || task.status == TaskStatus::Queued {
            return Err(CoreError::InvalidInput(
                "задача ещё выполняется — поставьте на паузу или дождитесь завершения".into(),
            ));
        }
        let TaskSource::PublicLink { url, public_key } = &task.source else {
            unreachable!();
        };
        let source = match detect_public_link(url) {
            Ok(s) => s,
            Err(_) => PublicSource::Yandex {
                key: public_key.clone(),
            },
        };
        let preserve_root = task.options.preserve_root_folder;
        let cancel = CancellationToken::new();
        let _ = self.store.delete_scan_checkpoint(task_id);
        let scan = match &source {
            PublicSource::Yandex { key } => {
                download::scan_public(self, key, preserve_root, task_id, None, &cancel, |_, _| {})
                    .await
            }
            PublicSource::MailRu { weblink } => {
                download::scan_mailru(
                    self,
                    weblink,
                    preserve_root,
                    task_id,
                    None,
                    &cancel,
                    |_, _| {},
                )
                .await
            }
            PublicSource::GoogleDrive { file_id } => {
                download::scan_google(
                    self,
                    file_id,
                    preserve_root,
                    task_id,
                    None,
                    &cancel,
                    |_, _| {},
                )
                .await
            }
        };
        let _ = self.store.delete_scan_checkpoint(task_id);
        let remote = match scan {
            Ok(download::ScanResult::Done { files, .. }) => files,
            Ok(download::ScanResult::Canceled) => {
                if resume_after {
                    let id = task_id.to_string();
                    let _ = self.start_download(&id).await;
                }
                let total = self.store.list_files(task_id)?.len() as u32;
                return Ok(RescanOutcome {
                    added_files: 0,
                    total_files: total,
                });
            }
            Err(e) => {
                if resume_after {
                    let id = task_id.to_string();
                    let _ = self.start_download(&id).await;
                }
                return Err(CoreError::Api(format!("обход ссылки: {e}")));
            }
        };
        // Пока шёл обход, задачу могли запустить или удалить — не смешиваем.
        if self.runtime(task_id).is_some() {
            return Err(CoreError::InvalidInput(
                "задача уже выполняется — проверка новых файлов отменена".into(),
            ));
        }
        let existing = self.store.list_files(task_id)?;
        if self.store.get_task(task_id)?.is_none() {
            return Err(CoreError::NotFound(format!("задача {task_id}")));
        }

        let mut seen_remote: HashSet<String> =
            existing.iter().map(|e| e.remote_path.clone()).collect();
        let mut seen_local: HashSet<String> =
            existing.iter().map(|e| path_key(&e.local_rel)).collect();
        let mut next_idx = existing
            .iter()
            .map(|e| e.idx)
            .max()
            .map(|m| m.saturating_add(1))
            .unwrap_or(0);
        let mut new_entries: Vec<FileEntry> = Vec::new();
        for f in remote {
            if !seen_remote.insert(f.remote_path.clone()) {
                continue; // этот файл уже есть в задаче
            }
            let mut local_rel = f.local_rel.clone();
            let key = path_key(&local_rel);
            if seen_local.contains(&key) {
                let parent = local_rel
                    .parent()
                    .map(|p| p.to_path_buf())
                    .unwrap_or_default();
                let name = local_rel
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("file")
                    .to_string();
                local_rel = download::unique_local(&parent, &name, &mut seen_local);
            } else {
                seen_local.insert(key);
            }
            new_entries.push(FileEntry {
                task_id: task_id.to_string(),
                idx: next_idx,
                remote_path: f.remote_path,
                local_rel,
                size: f.size,
                md5: f.md5,
                sha256: f.sha256,
                mrcloud_hash: f.mrcloud_hash,
                local_mtime_ms: None,
                status: FileStatus::Pending,
                bytes_done: 0,
                error: None,
            });
            next_idx = next_idx.saturating_add(1);
        }
        let total_files = (existing.len() + new_entries.len()) as u32;
        if new_entries.is_empty() {
            if resume_after {
                let id = task_id.to_string();
                let _ = self.start_download(&id).await;
            }
            return Ok(RescanOutcome {
                added_files: 0,
                total_files,
            });
        }
        for batch in new_entries.chunks(2000) {
            self.store.upsert_files(batch)?;
        }
        tracing::info!(
            task = %task_id,
            added = new_entries.len(),
            "проверка новых файлов: добавлены файлы"
        );
        // Запускаем/докачиваем задачу: старые Done/Skipped сохранятся,
        // новые Pending (и прежние незавершённые) пойдут в работу.
        let task_id_owned = task_id.to_string();
        self.start_download(&task_id_owned).await?;
        Ok(RescanOutcome {
            added_files: new_entries.len() as u32,
            total_files,
        })
    }

    /// Создать задачу выгрузки локальных файлов/папок на свой Диск (без запуска).
    /// `dest_dir` — папка на Диске (`/` или `/backups`).
    pub fn create_upload_task(
        &self,
        paths: Vec<std::path::PathBuf>,
        dest_dir: &str,
        options: TaskOptions,
    ) -> CoreResult<TaskId> {
        if paths.is_empty() {
            return Err(CoreError::InvalidInput(
                "не указаны файлы или папки для выгрузки".into(),
            ));
        }
        let cwd = std::env::current_dir().unwrap_or_default();
        let mut abs_paths: Vec<std::path::PathBuf> = Vec::with_capacity(paths.len());
        for p in paths {
            let abs = if p.is_absolute() {
                p.clone()
            } else {
                cwd.join(&p)
            };
            if std::fs::metadata(fs_path(&abs)).is_err() {
                return Err(CoreError::InvalidInput(format!(
                    "путь не найден: {}",
                    abs.display()
                )));
            }
            abs_paths.push(abs);
        }
        let remote_dir = upload::normalize_remote_dir(dest_dir);
        let title = abs_paths[0]
            .file_name()
            .map(|n| n.to_string_lossy().to_string());
        // Локальная папка задачи — общий родитель выгружаемых путей
        // (для «Папка: …» в детали и открытия проводника).
        let local_root = common_local_root(&abs_paths);
        let id = uuid::Uuid::new_v4().to_string();
        let now = now_ms();
        let task = Task {
            id: id.clone(),
            kind: TaskKind::Upload,
            status: TaskStatus::Queued,
            source: TaskSource::LocalPaths {
                paths: abs_paths,
                dest_dir: remote_dir,
            },
            title,
            dest_dir: local_root,
            total_files: 0,
            done_files: 0,
            total_bytes: 0,
            done_bytes: 0,
            skipped_files: 0,
            skipped_bytes: 0,
            error: None,
            created_at: now,
            updated_at: now,
            options,
            auto_rescan_enabled: false,
            auto_rescan_interval_minutes: yd_core::AUTO_RESCAN_DEFAULT_MINUTES,
            auto_rescan_next_at: None,
            active_ms: 0,
            active_bytes: 0,
        };
        self.store.upsert_task(&task)?;
        Ok(id)
    }

    // ---------- Команды ----------

    /// Обработка команды.
    pub async fn handle(self: &Arc<Self>, cmd: Command) -> CoreResult<()> {
        match cmd {
            Command::StartDownload { task_id } | Command::Resume(task_id) => {
                self.start_dispatch(&task_id).await
            }
            Command::StartUpload { task_id } => self.start_upload(&task_id).await,
            Command::Pause(task_id) => self.pause(&task_id),
            Command::Cancel(task_id) => self.cancel(&task_id),
            Command::Remove(task_id) => self.remove(&task_id),
            Command::VerifyOnly(task_id) => self.start_verify(&task_id).await,
        }
    }

    fn set_status(&self, rt: &Arc<TaskRuntime>, status: TaskStatus) -> CoreResult<()> {
        let old = rt.status();
        if old == TaskStatus::Running && status != TaskStatus::Running {
            rt.stop_active_timer();
        }
        rt.status
            .store(task_status_to_u8(status), Ordering::Relaxed);
        if old != TaskStatus::Running && status == TaskStatus::Running {
            rt.start_active_timer();
        }
        if let Err(e) = self.store.upsert_task(&rt.snapshot()) {
            tracing::warn!("не удалось сохранить статус задачи: {e}");
        }
        self.emit(EngineEvent::TaskChanged {
            task_id: rt.task_id().to_string(),
        });
        Ok(())
    }

    async fn start_download(self: &Arc<Self>, task_id: &TaskId) -> CoreResult<()> {
        if let Some(rt) = self.runtime(task_id) {
            if rt.status().is_active() || rt.status() == TaskStatus::Queued {
                return Ok(()); // уже идёт — идемпотентно
            }
            self.tasks
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .remove(task_id);
        }

        let task = self
            .store
            .get_task(task_id)?
            .ok_or_else(|| CoreError::NotFound(format!("задача {task_id}")))?;

        // Если список файлов уже есть (пауза/повтор) — продолжаем с ним; иначе сканируем.
        let stored_files = self.store.list_files(task_id)?;
        if !stored_files.is_empty() {
            // Чекпоинт обхода от прошлого запуска больше не нужен.
            let _ = self.store.delete_scan_checkpoint(task_id);
        }
        let slots: Option<Arc<Vec<FileSlot>>> = if stored_files.is_empty() {
            None
        } else {
            Some(Arc::new(
                stored_files
                    .iter()
                    .map(|e| {
                        let force = match e.status {
                            FileStatus::Done => FileStatus::Done,
                            FileStatus::Skipped => FileStatus::Skipped,
                            _ => FileStatus::Pending,
                        };
                        FileSlot::from_entry(e, Some(force))
                    })
                    .collect(),
            ))
        };

        let rt = TaskRuntime::new(&task);
        // Сразу Queued: задача встаёт в очередь на слот активной задачи
        // (обход/старт переводят её в Scanning/Running в координаторе).
        rt.status
            .store(task_status_to_u8(TaskStatus::Queued), Ordering::Relaxed);
        if let Some(s) = slots {
            // Пропущенные файлы (Skipped) не считаются в объёме и количестве.
            rt.total_files.store(
                s.iter()
                    .filter(|f| f.status() != FileStatus::Skipped)
                    .count() as u64,
                Ordering::Relaxed,
            );
            rt.total_bytes.store(
                s.iter()
                    .filter(|f| f.status() != FileStatus::Skipped)
                    .map(|f| f.size)
                    .sum(),
                Ordering::Relaxed,
            );
            rt.skipped_files.store(
                s.iter()
                    .filter(|f| f.status() == FileStatus::Skipped)
                    .count() as u64,
                Ordering::Relaxed,
            );
            rt.skipped_bytes.store(
                s.iter()
                    .filter(|f| f.status() == FileStatus::Skipped)
                    .map(|f| f.size)
                    .sum(),
                Ordering::Relaxed,
            );
            rt.done_files.store(
                s.iter().filter(|f| f.status() == FileStatus::Done).count() as u64,
                Ordering::Relaxed,
            );
            rt.done_bytes.store(
                s.iter()
                    .filter(|f| f.status() != FileStatus::Skipped)
                    .map(|f| {
                        if f.status() == FileStatus::Done {
                            f.size
                        } else {
                            f.bytes_done.load(Ordering::Relaxed)
                        }
                    })
                    .sum(),
                Ordering::Relaxed,
            );
            let _ = rt.slots.set(s);
        }
        let rt = Arc::new(rt);
        self.tasks
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(task_id.clone(), rt.clone());
        let _ = self.store.upsert_task(&rt.snapshot());
        self.emit(EngineEvent::TaskChanged {
            task_id: task_id.clone(),
        });

        let engine = self.clone();
        tokio::spawn(async move {
            engine.run_download(rt).await;
        });
        Ok(())
    }

    /// Отметить файлы задачи скачивания как «не скачивать» (`Skipped`)
    /// или вернуть их в очередь (`Pending`). Уже скачанные не трогаем;
    /// во время активной загрузки вернуть файл нельзя (сначала пауза).
    pub fn set_files_skipped(
        &self,
        task_id: &str,
        indices: &[u32],
        skipped: bool,
    ) -> CoreResult<()> {
        let task = self
            .store
            .get_task(task_id)?
            .ok_or_else(|| CoreError::NotFound(format!("задача {task_id}")))?;
        if task.kind != TaskKind::Download {
            return Err(CoreError::InvalidInput(
                "выбор файлов доступен только для задачи скачивания".into(),
            ));
        }
        let rt = self.runtime(task_id);
        let active = rt
            .as_ref()
            .map(|r| r.status().is_active() || r.status() == TaskStatus::Queued)
            .unwrap_or(false);
        if !skipped && active {
            return Err(CoreError::InvalidInput(
                "задача сейчас скачивается: поставьте её на паузу, отметьте файлы и нажмите «Продолжить»".into(),
            ));
        }
        let dest = task.dest_dir.clone();
        let slots = rt.as_ref().and_then(|r| r.slots.get().cloned());
        if let (Some(rt), Some(slots)) = (&rt, slots) {
            for &idx in indices {
                let Some(slot) = slots.get(idx as usize) else {
                    continue;
                };
                if slot.idx != idx {
                    continue;
                }
                match (skipped, slot.status()) {
                    (true, FileStatus::Done) | (true, FileStatus::Skipped) => {}
                    (true, _) => {
                        let had = slot.bytes_done.swap(0, Ordering::Relaxed);
                        if had > 0 {
                            add_task_bytes(rt, -(had as i64));
                        }
                        rt.total_files.fetch_sub(1, Ordering::Relaxed);
                        rt.total_bytes.fetch_sub(slot.size, Ordering::Relaxed);
                        rt.skipped_files.fetch_add(1, Ordering::Relaxed);
                        rt.skipped_bytes.fetch_add(slot.size, Ordering::Relaxed);
                        slot.set_error(None);
                        slot.set_status(FileStatus::Skipped);
                        let target = dest.join(&slot.local_rel);
                        let _ = std::fs::remove_file(fs_path(&verify::part_path(&target)));
                        rt.touch(idx);
                    }
                    (false, FileStatus::Skipped) => {
                        slot.bytes_done.store(0, Ordering::Relaxed);
                        slot.set_error(None);
                        slot.set_status(FileStatus::Pending);
                        rt.total_files.fetch_add(1, Ordering::Relaxed);
                        rt.total_bytes.fetch_add(slot.size, Ordering::Relaxed);
                        rt.skipped_files.fetch_sub(1, Ordering::Relaxed);
                        rt.skipped_bytes.fetch_sub(slot.size, Ordering::Relaxed);
                        rt.touch(idx);
                    }
                    (false, _) => {}
                }
            }
            let _ = self.flush_dirty(rt);
            let _ = self.store.upsert_task(&rt.snapshot());
        } else {
            // Рантайма нет (пауза/завершена/ошибка) — правим записи в Store.
            let mut files = self.store.list_files(task_id)?;
            let mut changed: Vec<FileEntry> = Vec::new();
            for &idx in indices {
                let Some(e) = files.iter_mut().find(|f| f.idx == idx) else {
                    continue;
                };
                match (skipped, e.status) {
                    (true, FileStatus::Done) | (true, FileStatus::Skipped) => {}
                    (true, _) => {
                        e.status = FileStatus::Skipped;
                        e.bytes_done = 0;
                        e.error = None;
                        let target = dest.join(&e.local_rel);
                        let _ = std::fs::remove_file(fs_path(&verify::part_path(&target)));
                        changed.push(e.clone());
                    }
                    (false, FileStatus::Skipped) => {
                        e.status = FileStatus::Pending;
                        e.bytes_done = 0;
                        e.error = None;
                        changed.push(e.clone());
                    }
                    (false, _) => {}
                }
            }
            if !changed.is_empty() {
                self.store.upsert_files(&changed)?;
            }
            let live: Vec<&FileEntry> = files
                .iter()
                .filter(|f| f.status != FileStatus::Skipped)
                .collect();
            let mut t = task.clone();
            t.total_files = live.len() as u64;
            t.total_bytes = live.iter().map(|f| f.size).sum();
            t.done_files = live.iter().filter(|f| f.status == FileStatus::Done).count() as u64;
            t.done_bytes = live.iter().map(|f| f.bytes_done).sum();
            t.skipped_files = files
                .iter()
                .filter(|f| f.status == FileStatus::Skipped)
                .count() as u64;
            t.skipped_bytes = files
                .iter()
                .filter(|f| f.status == FileStatus::Skipped)
                .map(|f| f.size)
                .sum();
            t.updated_at = now_ms();
            self.store.upsert_task(&t)?;
        }
        self.emit(EngineEvent::TaskChanged {
            task_id: task_id.to_string(),
        });
        Ok(())
    }

    /// Запуск/продолжение задачи по её виду (скачивание/выгрузка).
    async fn start_dispatch(self: &Arc<Self>, task_id: &TaskId) -> CoreResult<()> {
        let kind = match self.store.get_task(task_id)? {
            Some(t) => t.kind,
            None => return Err(CoreError::NotFound(format!("задача {task_id}"))),
        };
        if kind == TaskKind::Upload {
            self.start_upload(task_id).await
        } else {
            self.start_download(task_id).await
        }
    }

    async fn start_upload(self: &Arc<Self>, task_id: &TaskId) -> CoreResult<()> {
        if let Some(rt) = self.runtime(task_id) {
            if rt.status().is_active() || rt.status() == TaskStatus::Queued {
                return Ok(()); // уже идёт — идемпотентно
            }
            self.tasks
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .remove(task_id);
        }
        let task = self
            .store
            .get_task(task_id)?
            .ok_or_else(|| CoreError::NotFound(format!("задача {task_id}")))?;
        if task.kind != TaskKind::Upload {
            return Err(CoreError::InvalidInput(
                "задача не является выгрузкой на Диск".into(),
            ));
        }
        if !self.api.has_token() {
            return Err(CoreError::InvalidInput(
                "аккаунт Яндекс.Диска не подключён: введите OAuth-токен в настройках".into(),
            ));
        }

        // Если список файлов уже есть (пауза/ошибка/повтор) — продолжаем с ним
        // (Done/AlreadyExists остаются, остальные — заново); иначе обходим пути.
        let stored_files = self.store.list_files(task_id)?;
        let slots: Option<Arc<Vec<FileSlot>>> = if stored_files.is_empty() {
            None
        } else {
            Some(Arc::new(
                stored_files
                    .iter()
                    .map(|e| {
                        let force = match e.status {
                            FileStatus::Done | FileStatus::AlreadyExists => e.status,
                            _ => FileStatus::Pending,
                        };
                        let slot = FileSlot::from_entry(e, Some(force));
                        if !matches!(force, FileStatus::Done | FileStatus::AlreadyExists) {
                            slot.bytes_done.store(0, Ordering::Relaxed);
                        }
                        slot
                    })
                    .collect(),
            ))
        };

        let rt = TaskRuntime::new(&task);
        // Сразу Queued: задача встаёт в очередь на слот активной задачи
        // (обход/старт переводят её в Scanning/Running в координаторе).
        rt.status
            .store(task_status_to_u8(TaskStatus::Queued), Ordering::Relaxed);
        if let Some(s) = slots {
            let finished =
                |st: FileStatus| matches!(st, FileStatus::Done | FileStatus::AlreadyExists);
            rt.total_files.store(s.len() as u64, Ordering::Relaxed);
            rt.total_bytes
                .store(s.iter().map(|f| f.size).sum(), Ordering::Relaxed);
            rt.done_files.store(
                s.iter().filter(|f| finished(f.status())).count() as u64,
                Ordering::Relaxed,
            );
            rt.done_bytes.store(
                s.iter()
                    .filter(|f| finished(f.status()))
                    .map(|f| f.size)
                    .sum(),
                Ordering::Relaxed,
            );
            let _ = rt.slots.set(s);
        }
        let rt = Arc::new(rt);
        self.tasks
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(task_id.clone(), rt.clone());
        let _ = self.store.upsert_task(&rt.snapshot());
        self.emit(EngineEvent::TaskChanged {
            task_id: task_id.clone(),
        });

        let engine = self.clone();
        tokio::spawn(async move {
            engine.run_upload(rt).await;
        });
        Ok(())
    }

    async fn start_verify(self: &Arc<Self>, task_id: &TaskId) -> CoreResult<()> {
        if let Some(rt) = self.runtime(task_id) {
            if rt.status().is_active() || rt.status() == TaskStatus::Queued {
                return Ok(());
            }
            self.tasks
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .remove(task_id);
        }
        let task = self
            .store
            .get_task(task_id)?
            .ok_or_else(|| CoreError::NotFound(format!("задача {task_id}")))?;
        if task.kind == TaskKind::Upload {
            return Err(CoreError::InvalidInput(
                "проверка хэшей для задачи выгрузки не поддерживается".into(),
            ));
        }
        let files = self.store.list_files(task_id)?;
        if files.is_empty() {
            return Err(CoreError::InvalidInput(
                "у задачи нет файлов для проверки".into(),
            ));
        }
        // verify-only проверяет только файлы, которые уже скачаны целиком:
        // готовые (Done) и провалившие проверку ранее (Failed, но без .part —
        // их можно перепроверить, например после замены файла). Недокачанные
        // (с .part, Pending/пауза) не трогаем — они появятся после докачки.
        let dest_dir = task.dest_dir.clone();
        let include: Vec<bool> = files
            .iter()
            .map(|e| {
                let target = dest_dir.join(&e.local_rel);
                e.status == FileStatus::Done
                    || (e.status == FileStatus::Failed
                        && std::fs::metadata(fs_path(&crate::verify::part_path(&target))).is_err())
            })
            .collect();
        let checked = include.iter().filter(|&&b| b).count();
        if checked == 0 {
            return Err(CoreError::InvalidInput(
                "нет готовых файлов для проверки (задача ещё не докачана)".into(),
            ));
        }
        let slots: Vec<FileSlot> = files
            .iter()
            .zip(include.iter())
            .map(|(e, &inc)| {
                let force = if inc {
                    FileStatus::Done
                } else {
                    FileStatus::Pending
                };
                FileSlot::from_entry(e, Some(force))
            })
            .collect();
        let rt = TaskRuntime::new(&task);
        rt.total_files.store(checked as u64, Ordering::Relaxed);
        rt.total_bytes.store(0, Ordering::Relaxed);
        rt.done_files.store(0, Ordering::Relaxed);
        rt.done_bytes.store(0, Ordering::Relaxed);
        rt.status
            .store(task_status_to_u8(TaskStatus::Verifying), Ordering::Relaxed);
        let _ = rt.slots.set(Arc::new(slots));
        *rt.error.lock().unwrap_or_else(|e| e.into_inner()) = None;
        let rt = Arc::new(rt);
        self.tasks
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(task_id.clone(), rt.clone());
        let _ = self.store.upsert_task(&rt.snapshot());
        self.emit(EngineEvent::TaskChanged {
            task_id: task_id.clone(),
        });

        let engine = self.clone();
        tokio::spawn(async move {
            let outcome = engine.verify_coordinator(&rt).await;
            engine.finish(&rt, outcome).await;
        });
        Ok(())
    }

    fn pause(&self, task_id: &str) -> CoreResult<()> {
        if let Some(rt) = self.runtime(task_id) {
            rt.request_pause();
            return Ok(());
        }
        if let Some(mut t) = self.store.get_task(task_id)?
            && t.status.is_active()
        {
            t.status = TaskStatus::Paused;
            t.updated_at = now_ms();
            self.store.upsert_task(&t)?;
            self.emit(EngineEvent::TaskChanged {
                task_id: t.id.clone(),
            });
        }
        Ok(())
    }

    fn cancel(&self, task_id: &str) -> CoreResult<()> {
        if let Some(rt) = self.runtime(task_id) {
            rt.request_cancel();
            return Ok(());
        }
        if let Some(mut t) = self.store.get_task(task_id)?
            && !t.status.is_terminal()
        {
            let delete_parts = !t.options.keep_part_on_cancel;
            t.status = TaskStatus::Canceled;
            t.updated_at = now_ms();
            self.store.upsert_task(&t)?;
            if delete_parts {
                let files = self.store.list_files(task_id)?;
                for f in files {
                    if f.status != FileStatus::Done {
                        let p = verify::part_path(&t.dest_dir.join(&f.local_rel));
                        let _ = std::fs::remove_file(fs_path(&p));
                    }
                }
            }
            self.emit(EngineEvent::TaskChanged {
                task_id: t.id.clone(),
            });
        }
        Ok(())
    }

    fn remove(&self, task_id: &str) -> CoreResult<()> {
        let rt = self
            .tasks
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .remove(task_id);
        if let Some(rt) = rt {
            rt.request_remove();
        }
        // Недокачанные `.part` этой задачи удаляем; готовые файлы на диске
        // остаются — из списка убирается только задача.
        if let Some(t) = self.store.get_task(task_id)? {
            let files = self.store.list_files(task_id)?;
            for f in files {
                if f.status != FileStatus::Done && f.status != FileStatus::Skipped {
                    let target = t.dest_dir.join(&f.local_rel);
                    let _ = std::fs::remove_file(fs_path(&verify::part_path(&target)));
                }
            }
        }
        {
            let _commit = self.scan_commit.lock().unwrap_or_else(|e| e.into_inner());
            self.store.delete_task(task_id)?;
        }
        self.emit(EngineEvent::TaskChanged {
            task_id: task_id.to_string(),
        });
        Ok(())
    }

    /// Удалить задачу вместе со скачанными файлами: только для скачивания.
    /// Останавливает рантайм и ждёт его завершения, затем удаляет только файлы,
    /// записанные в задаче (готовые и `.part`), пустые папки под `dest_dir`
    /// (саму папку скачивания не трогаем). Исходные файлы выгрузки не удаляются.
    pub async fn remove_with_files(self: &Arc<Self>, task_id: &str) -> CoreResult<u64> {
        let Some(task) = self.store.get_task(task_id)? else {
            return Err(CoreError::NotFound(format!("задача {task_id}")));
        };
        if task.kind != TaskKind::Download {
            return Err(CoreError::InvalidInput(
                "удалить вместе с файлами можно только задачу скачивания".into(),
            ));
        }
        let rt = self
            .tasks
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .remove(task_id);
        if let Some(rt) = rt {
            rt.request_remove();
            let done = rt.done.clone();
            if tokio::time::timeout(Duration::from_secs(30), done.cancelled())
                .await
                .is_err()
            {
                return Err(CoreError::InvalidInput(format!(
                    "задача {task_id} не остановилась за 30 с — файлы не тронуты, повторите удаление позже"
                )));
            }
        }
        // Список файлов читаем после остановки рантайма: активный обход мог
        // успеть добавить записи между первым чтением и отменой.
        let files = self.store.list_files(task_id)?;
        let dest = task.dest_dir.clone();
        let removed_files =
            tokio::task::spawn_blocking(move || delete_download_files(&dest, &files))
                .await
                .unwrap_or(0);
        // Удаляем запись задачи и её файлы из Store (основные файлы уже удалены).
        self.remove(task_id)?;
        tracing::info!(
            task = %task_id,
            files = removed_files,
            "задача удалена вместе с файлами"
        );
        Ok(removed_files)
    }

    /// При старте приложения: незавершённые задачи (Running/Scanning/Verifying,
    /// а также ждущие слот Queued) переводятся в Paused, файлы
    /// `Downloading/Verifying/Uploading` — в `Paused`. Возвращает число
    /// затронутых задач.
    pub fn recover_on_startup(&self) -> CoreResult<usize> {
        let tasks = self.store.list_tasks()?;
        // Миграция: раньше у выгрузки конфликт 409 (файл уже на Диске) писался
        // как `Skipped` (теперь это только «не скачивать» у скачивания).
        for t in &tasks {
            if t.kind != TaskKind::Upload {
                continue;
            }
            let files = self.store.list_files(&t.id)?;
            let changed: Vec<FileEntry> = files
                .into_iter()
                .filter(|f| f.status == FileStatus::Skipped)
                .map(|mut f| {
                    f.status = FileStatus::AlreadyExists;
                    f
                })
                .collect();
            if !changed.is_empty() {
                self.store.upsert_files(&changed)?;
            }
        }
        let mut n = 0usize;
        for mut t in tasks {
            // Queued после перезапуска не имеет рантайма и сам никогда не
            // стартует — переводим в Paused, как и активные задачи.
            if !t.status.is_active() && t.status != TaskStatus::Queued {
                continue;
            }
            let files = self.store.list_files(&t.id)?;
            let mut changed: Vec<FileEntry> = Vec::new();
            for mut f in files {
                if matches!(
                    f.status,
                    FileStatus::Downloading | FileStatus::Verifying | FileStatus::Uploading
                ) {
                    f.status = FileStatus::Paused;
                    changed.push(f);
                }
            }
            if !changed.is_empty() {
                self.store.upsert_files(&changed)?;
            }
            t.status = TaskStatus::Paused;
            t.updated_at = now_ms();
            self.store.upsert_task(&t)?;
            n += 1;
        }
        Ok(n)
    }

    // ---------- Координатор загрузки ----------

    async fn run_download(self: Arc<Self>, rt: Arc<TaskRuntime>) {
        // Название задачи — имя корня ссылки. Пока задача ждёт слот (или идёт
        // обход), запрашиваем его отдельным лёгким запросом метаданных, чтобы
        // в очереди и окне «Запустить сейчас» было имя, а не «Задача <id>».
        let need_title = rt.slots.get().is_none()
            && rt.title.lock().unwrap_or_else(|e| e.into_inner()).is_none()
            && rt.task_base().title.is_none();
        if need_title {
            let engine = self.clone();
            let rt_title = rt.clone();
            tokio::spawn(async move {
                engine.prefetch_root_title(&rt_title).await;
            });
        }
        let Some(reservation) = self.reserve_task_slot(&rt) else {
            self.finish(&rt, stop_outcome(&rt)).await;
            return;
        };
        // Фаза 1 (обход ссылки) идёт сразу, ещё до получения слота: у задачи
        // в очереди появляются название, размер и список файлов, а статус
        // остаётся Queued. Если слот свободен — задача уже активна и получает
        // привычный статус Scanning.
        if rt.slots.get().is_none() {
            if reservation.is_active() {
                let _ = self.set_status(&rt, TaskStatus::Scanning);
            }
            let outcome = self.scan_phase(&rt, &reservation).await;
            match outcome {
                ScanPhaseOutcome::Ready => {
                    // Слот могли выдать уже после завершения обхода (гонка
                    // с последним уведомлением очереди) — статус всё равно
                    // должен стать Scanning до перехода в Running.
                    if reservation.is_active()
                        && rt.status() == TaskStatus::Queued
                        && !rt.cancel.is_cancelled()
                    {
                        let _ = self.set_status(&rt, TaskStatus::Scanning);
                    }
                }
                ScanPhaseOutcome::Stopped => {
                    drop(reservation);
                    self.finish(&rt, stop_outcome(&rt)).await;
                    return;
                }
                ScanPhaseOutcome::Failed(msg) => {
                    drop(reservation);
                    self.finish(&rt, RunOutcome::Failed(msg)).await;
                    return;
                }
            }
        }
        let Some(slot) = reservation.wait(&rt.cancel).await else {
            self.finish(&rt, stop_outcome(&rt)).await;
            return;
        };
        let outcome = self.download_coordinator(&rt).await;
        self.finish(&rt, outcome).await;
        drop(slot);
    }

    /// Имя корня публичной ссылки одним запросом метаданных (без обхода).
    async fn fetch_public_root_title(&self, source: &PublicSource) -> Option<String> {
        let name = match source {
            PublicSource::Yandex { key } => self
                .api
                .public_meta(key, None, 1, 0)
                .await
                .ok()
                .and_then(|r| r.name),
            PublicSource::MailRu { weblink } => {
                self.mailru.meta(weblink).await.ok().map(|m| m.name)
            }
            PublicSource::GoogleDrive { file_id } => {
                self.google.meta(file_id).await.ok().map(|m| m.name)
            }
        }?;
        let name = name.trim().to_string();
        if name.is_empty() { None } else { Some(name) }
    }

    /// Подставить имя корня ссылки в название задачи, если его ещё нет:
    /// пользователь не переименовал задачу и обход не успел задать своё.
    async fn prefetch_root_title(&self, rt: &Arc<TaskRuntime>) {
        let TaskSource::PublicLink { url, public_key } = &rt.task_base().source else {
            return;
        };
        let source = detect_public_link(url).unwrap_or(PublicSource::Yandex {
            key: public_key.clone(),
        });
        let Some(name) = self.fetch_public_root_title(&source).await else {
            return;
        };
        if rt.is_removed() {
            return;
        }
        let task_id = rt.task_id().to_string();
        let current = self.runtime(&task_id).is_some_and(|r| Arc::ptr_eq(&r, rt));
        let mut updated = false;
        if current {
            let mut title = rt.title.lock().unwrap_or_else(|e| e.into_inner());
            if title.is_some() || rt.task_base().title.is_some() {
                return;
            }
            *title = Some(name.clone());
            updated = true;
        }
        // Только поле title отдельной транзакцией: параллельное завершение
        // задачи не потеряет статус/счётчики и не вернёт «Scanning».
        match self.store.set_task_title_if_empty(&task_id, &name) {
            Ok(true) => updated = true,
            Ok(false) => {}
            Err(e) => tracing::warn!("не удалось сохранить название задачи: {e}"),
        }
        if updated {
            self.emit(EngineEvent::TaskChanged { task_id });
        }
    }

    /// Обход ссылки с отслеживанием очереди: если слот активной задачи
    /// выдали посреди обхода, статус сразу переключается в `Scanning` (а не
    /// остаётся `Queued` до конца обхода).
    async fn scan_phase(
        self: &Arc<Self>,
        rt: &Arc<TaskRuntime>,
        reservation: &TaskReservation,
    ) -> ScanPhaseOutcome {
        let set_scanning = || {
            if rt.status() == TaskStatus::Queued && !rt.cancel.is_cancelled() {
                let _ = self.set_status(rt, TaskStatus::Scanning);
            }
        };
        if reservation.is_active() {
            set_scanning();
        }
        // Слот обхода: не больше MAX_CONCURRENT_SCANS одновременных обходов.
        // Ожидание прерывается отменой; если задаче дали слот активной, пока
        // она ждёт разрешение на обход, статус сразу становится Scanning.
        let permit: Option<OwnedSemaphorePermit> = {
            let acquire = self.scan_slots.clone().acquire_owned();
            tokio::pin!(acquire);
            let mut watch_active = !reservation.is_active();
            loop {
                tokio::select! {
                    permit = &mut acquire => break permit.ok(),
                    _ = rt.cancel.cancelled() => break None,
                    active = reservation.wait_active(&rt.cancel), if watch_active => {
                        watch_active = false;
                        if active {
                            set_scanning();
                        } else {
                            break None;
                        }
                    }
                }
            }
        };
        let Some(_permit) = permit else {
            return ScanPhaseOutcome::Stopped;
        };
        if reservation.is_active() {
            set_scanning();
            return self.scan_download(rt).await;
        }
        let mut scan = std::pin::pin!(self.scan_download(rt));
        tokio::select! {
            outcome = &mut scan => outcome,
            active = reservation.wait_active(&rt.cancel) => {
                if active {
                    set_scanning();
                }
                scan.await
            }
        }
    }

    /// Фаза 1 скачивания: обход публичной ссылки, запись списка файлов и
    /// счётчиков в Store/рантайм. Вызывается до получения слота очереди,
    /// чтобы у задачи в очереди сразу были название, размер и файлы.
    async fn scan_download(self: &Arc<Self>, rt: &Arc<TaskRuntime>) -> ScanPhaseOutcome {
        // Список файлов уже известен (пауза/повтор) — обходить нечего.
        if rt.slots.get().is_none() {
            let (link_url, public_key) = match &rt.task_base().source {
                TaskSource::PublicLink { url, public_key } => (url.clone(), public_key.clone()),
                _ => {
                    return ScanPhaseOutcome::Failed("задача не является публичной ссылкой".into());
                }
            };
            let source = match detect_public_link(&link_url) {
                Ok(s) => s,
                Err(_) => PublicSource::Yandex { key: public_key },
            };
            let preserve_root = rt.task_base().options.preserve_root_folder;
            let task_id = rt.task_id().to_string();
            // Чекпоинт обхода от прерванного сканирования: продолжаем с
            // сохранённой папки/смещения, а не начинаем с нуля.
            let checkpoint = match self.store.get_scan_checkpoint(&task_id) {
                Ok(Some(bytes)) => match serde_json::from_slice::<download::ScanState>(&bytes) {
                    Ok(cp) => Some(cp),
                    Err(e) => {
                        tracing::warn!("чекпоинт обхода задачи {task_id} не разобран: {e}");
                        let _ = self.store.delete_scan_checkpoint(&task_id);
                        None
                    }
                },
                Ok(None) => None,
                Err(e) => {
                    tracing::warn!("не удалось прочитать чекпоинт обхода: {e}");
                    None
                }
            };
            let mut last_emit = Instant::now();
            let on_progress = |files: usize, bytes: u64| {
                rt.total_files.store(files as u64, Ordering::Relaxed);
                rt.total_bytes.store(bytes, Ordering::Relaxed);
                if last_emit.elapsed() >= Duration::from_millis(500) {
                    last_emit = Instant::now();
                    self.emit(EngineEvent::TaskChanged {
                        task_id: rt.task_id().to_string(),
                    });
                }
            };
            let scan = match &source {
                PublicSource::Yandex { key } => {
                    download::scan_public(
                        self,
                        key,
                        preserve_root,
                        &task_id,
                        checkpoint,
                        &rt.cancel,
                        on_progress,
                    )
                    .await
                }
                PublicSource::MailRu { weblink } => {
                    download::scan_mailru(
                        self,
                        weblink,
                        preserve_root,
                        &task_id,
                        checkpoint,
                        &rt.cancel,
                        on_progress,
                    )
                    .await
                }
                PublicSource::GoogleDrive { file_id } => {
                    download::scan_google(
                        self,
                        file_id,
                        preserve_root,
                        &task_id,
                        checkpoint,
                        &rt.cancel,
                        on_progress,
                    )
                    .await
                }
            };

            let (root_name, remote) = match scan {
                Ok(download::ScanResult::Canceled) => return ScanPhaseOutcome::Stopped,
                Ok(download::ScanResult::Done { root_name, files }) => (root_name, files),
                Err(e) => return ScanPhaseOutcome::Failed(format!("обход ссылки: {e}")),
            };
            // Название задачи — имя корня публичной ссылки (если ещё не задано).
            if let Some(name) = root_name {
                let cur = rt.title.lock().unwrap_or_else(|e| e.into_inner()).clone();
                if cur.is_none() && rt.task_base().title.is_none() {
                    rt.set_title(Some(name));
                }
            }

            if rt.cancel.is_cancelled() || rt.is_removed() {
                return ScanPhaseOutcome::Stopped;
            }

            // Список файлов: строим слоты, пишем в базу батчами по 2000.
            let task_id = rt.task_id().to_string();
            let entries: Vec<FileEntry> = remote
                .iter()
                .enumerate()
                .map(|(i, f)| FileEntry {
                    task_id: task_id.clone(),
                    idx: i as u32,
                    remote_path: f.remote_path.clone(),
                    local_rel: f.local_rel.clone(),
                    size: f.size,
                    md5: f.md5.clone(),
                    sha256: f.sha256.clone(),
                    mrcloud_hash: f.mrcloud_hash.clone(),
                    local_mtime_ms: None,
                    status: FileStatus::Pending,
                    bytes_done: 0,
                    error: None,
                })
                .collect();
            {
                // Запись результата обхода и удаление задачи не должны
                // перемешиваться: иначе remove удалит запись, а обход сразу
                // же допишет её обратно.
                let _commit = self.scan_commit.lock().unwrap_or_else(|e| e.into_inner());
                if rt.cancel.is_cancelled() || rt.is_removed() {
                    return ScanPhaseOutcome::Stopped;
                }
                if let Err(e) = self.store.clear_files(&task_id) {
                    return ScanPhaseOutcome::Failed(format!("запись списка файлов: {e}"));
                }
                for batch in entries.chunks(2000) {
                    if let Err(e) = self.store.upsert_files(batch) {
                        return ScanPhaseOutcome::Failed(format!("запись списка файлов: {e}"));
                    }
                }
                let slots: Vec<FileSlot> = entries
                    .iter()
                    .map(|e| FileSlot::from_entry(e, Some(FileStatus::Pending)))
                    .collect();
                rt.total_files.store(slots.len() as u64, Ordering::Relaxed);
                rt.total_bytes
                    .store(slots.iter().map(|f| f.size).sum(), Ordering::Relaxed);
                rt.done_files.store(0, Ordering::Relaxed);
                rt.done_bytes.store(0, Ordering::Relaxed);
                rt.skipped_files.store(0, Ordering::Relaxed);
                rt.skipped_bytes.store(0, Ordering::Relaxed);
                let _ = rt.slots.set(Arc::new(slots));
                if let Err(e) = self.store.upsert_task(&rt.snapshot()) {
                    tracing::warn!("не удалось сохранить задачу после сканирования: {e}");
                }
                if let Err(e) = self.store.delete_scan_checkpoint(&task_id) {
                    tracing::warn!("не удалось удалить чекпоинт обхода: {e}");
                }
            }
            self.emit(EngineEvent::TaskChanged {
                task_id: task_id.clone(),
            });
        }
        ScanPhaseOutcome::Ready
    }

    async fn download_coordinator(self: &Arc<Self>, rt: &Arc<TaskRuntime>) -> RunOutcome {
        // Старые задачи без названия (список файлов уже есть, обход не нужен):
        // берём имя корня ссылки одним запросом метаданных.
        let has_title = rt.title.lock().unwrap_or_else(|e| e.into_inner()).is_some()
            || rt.task_base().title.is_some();
        if rt.slots.get().is_some()
            && !has_title
            && let TaskSource::PublicLink { url, public_key } = &rt.task_base().source
        {
            let source = detect_public_link(url).unwrap_or(PublicSource::Yandex {
                key: public_key.clone(),
            });
            if let Some(name) = self.fetch_public_root_title(&source).await {
                rt.set_title(Some(name));
                if let Err(e) = self.store.upsert_task(&rt.snapshot()) {
                    tracing::warn!("не удалось сохранить название задачи: {e}");
                }
            }
        }

        let Some(slots) = rt.slots.get().cloned() else {
            return RunOutcome::Failed("нет списка файлов".into());
        };
        if rt.stop_reason() != StopReason::None {
            return stop_outcome(rt);
        }

        // Фаза 2: пул воркеров + тикер прогресса/чекпоинтов.
        let _ = self.set_status(rt, TaskStatus::Running);

        let mut indices: Vec<u32> = slots
            .iter()
            .filter(|s| !matches!(s.status(), FileStatus::Done | FileStatus::Skipped))
            .map(|s| s.idx)
            .collect();
        // Крупные файлы — первыми: меньше «хвост» в конце.
        indices.sort_by(|a, b| slots[*b as usize].size.cmp(&slots[*a as usize].size));
        let queue = Arc::new(Mutex::new(VecDeque::from(indices)));

        let concurrency = rt
            .task_base()
            .options
            .concurrency
            .unwrap_or(self.concurrency())
            .max(1);

        let stop_ticker = CancellationToken::new();
        let ticker = {
            let engine = self.clone();
            let rt = rt.clone();
            let stop = stop_ticker.clone();
            tokio::spawn(async move {
                ticker_loop(engine, rt, stop).await;
            })
        };

        let mut joinset = JoinSet::new();
        for _ in 0..concurrency {
            let engine = self.clone();
            let rt_worker = rt.clone();
            let slots_worker = slots.clone();
            let queue_worker = queue.clone();
            joinset.spawn(async move {
                download::worker_loop(engine, rt_worker, slots_worker, queue_worker).await;
            });
        }
        while joinset.join_next().await.is_some() {}

        stop_ticker.cancel();
        let _ = ticker.await;

        if rt.stop_reason() != StopReason::None {
            return stop_outcome(rt);
        }

        let not_done = slots
            .iter()
            .filter(|s| !matches!(s.status(), FileStatus::Done | FileStatus::Skipped))
            .count();
        if not_done == 0 {
            RunOutcome::Completed
        } else {
            RunOutcome::Failed(format!("не скачано файлов: {not_done}"))
        }
    }

    // ---------- Координатор выгрузки ----------

    async fn run_upload(self: Arc<Self>, rt: Arc<TaskRuntime>) {
        let Some(slot) = self.acquire_task_slot(&rt).await else {
            self.finish(&rt, stop_outcome(&rt)).await;
            return;
        };
        let outcome = self.upload_coordinator(&rt).await;
        self.finish(&rt, outcome).await;
        drop(slot);
    }

    async fn upload_coordinator(self: &Arc<Self>, rt: &Arc<TaskRuntime>) -> RunOutcome {
        // Фаза 1: обход локальных путей (если списка файлов ещё нет).
        if rt.slots.get().is_none() {
            let _ = self.set_status(rt, TaskStatus::Scanning);
            let (paths, remote_dir) = match &rt.task_base().source {
                TaskSource::LocalPaths { paths, dest_dir } => (paths.clone(), dest_dir.clone()),
                _ => return RunOutcome::Failed("задача не является выгрузкой".into()),
            };
            let cancel = rt.cancel.clone();
            let scan = match tokio::task::spawn_blocking(move || {
                upload::scan_local(&paths, &remote_dir, &cancel)
            })
            .await
            {
                Ok(Ok(s)) => s,
                Ok(Err(e)) => return RunOutcome::Failed(format!("обход папок: {e}")),
                Err(e) => return RunOutcome::Failed(format!("обход папок: {e}")),
            };
            if rt.cancel.is_cancelled() {
                return stop_outcome(rt);
            }
            if scan.files.is_empty() && scan.dirs.is_empty() {
                return RunOutcome::Failed("нечего выгружать: файлов не найдено".into());
            }
            // Проверка свободного места до старта: суммарный объём файлов
            // против свободного места на Диске (ответ 507 не придётся ждать).
            let required: u64 = scan.files.iter().map(|f| f.size).sum();
            match self.api.disk_info().await {
                Ok(info) => {
                    if let Some(msg) = upload::insufficient_space_message(
                        required,
                        info.total_space,
                        info.used_space,
                    ) {
                        return RunOutcome::Failed(msg);
                    }
                }
                Err(e) if matches!(e.status(), Some(401) | Some(403)) => {
                    return RunOutcome::Failed(format!(
                        "проверка аккаунта: {}",
                        upload::explain_upload_error(&e)
                    ));
                }
                Err(e) => {
                    tracing::warn!("не удалось проверить свободное место на Диске: {e}");
                }
            }

            let task_id = rt.task_id().to_string();
            let entries: Vec<FileEntry> = scan
                .files
                .iter()
                .enumerate()
                .map(|(i, f)| FileEntry {
                    task_id: task_id.clone(),
                    idx: i as u32,
                    remote_path: f.remote_path.clone(),
                    local_rel: f.local_abs.clone(),
                    size: f.size,
                    md5: None,
                    sha256: None,
                    mrcloud_hash: None,
                    local_mtime_ms: f.mtime_ms,
                    status: FileStatus::Pending,
                    bytes_done: 0,
                    error: None,
                })
                .collect();
            if let Err(e) = self.store.clear_files(&task_id) {
                return RunOutcome::Failed(format!("запись списка файлов: {e}"));
            }
            for batch in entries.chunks(2000) {
                if let Err(e) = self.store.upsert_files(batch) {
                    return RunOutcome::Failed(format!("запись списка файлов: {e}"));
                }
            }
            // Папки на Диске создаём заранее (включая пустые): родители раньше
            // детей (по глубине), внутри уровня — параллельно с ограничением;
            // успехи попадают в folder_cache задачи, поэтому upload_one не
            // повторяет create_folder для каждого файла/попытки.
            if !scan.dirs.is_empty() {
                let mut dirs = scan.dirs.clone();
                dirs.sort_by_key(|d| (d.matches('/').count(), d.clone()));
                dirs.dedup();
                let max_depth = dirs
                    .iter()
                    .map(|d| d.matches('/').count())
                    .max()
                    .unwrap_or(0);
                let folder_conc = self.concurrency().clamp(4, 16);
                for depth in 1..=max_depth {
                    let group: Vec<String> = dirs
                        .iter()
                        .filter(|d| d.matches('/').count() == depth)
                        .cloned()
                        .collect();
                    if group.is_empty() {
                        continue;
                    }
                    if rt.cancel.is_cancelled() {
                        return stop_outcome(rt);
                    }
                    use futures::StreamExt;
                    let mut stream = futures::stream::iter(group.into_iter().map(|d| {
                        let engine = self.clone();
                        let rt = rt.clone();
                        async move {
                            let res = upload::ensure_folder_cached(&engine, &rt, &d).await;
                            (d, res)
                        }
                    }))
                    .buffer_unordered(folder_conc);
                    while let Some((d, res)) = stream.next().await {
                        match res {
                            upload::FolderOutcome::Ok => {}
                            upload::FolderOutcome::Stopped => return stop_outcome(rt),
                            upload::FolderOutcome::Failed(e) => {
                                tracing::warn!("папка {d} на Диске не создана: {e}");
                            }
                        }
                    }
                    if rt.cancel.is_cancelled() {
                        return stop_outcome(rt);
                    }
                }
            }
            let slots: Vec<FileSlot> = entries
                .iter()
                .map(|e| FileSlot::from_entry(e, Some(FileStatus::Pending)))
                .collect();
            rt.total_files.store(slots.len() as u64, Ordering::Relaxed);
            rt.total_bytes
                .store(slots.iter().map(|f| f.size).sum(), Ordering::Relaxed);
            rt.done_files.store(0, Ordering::Relaxed);
            rt.done_bytes.store(0, Ordering::Relaxed);
            let _ = rt.slots.set(Arc::new(slots));
            if let Err(e) = self.store.upsert_task(&rt.snapshot()) {
                tracing::warn!("не удалось сохранить задачу после обхода: {e}");
            }
            self.emit(EngineEvent::TaskChanged {
                task_id: task_id.clone(),
            });
        }

        let Some(slots) = rt.slots.get().cloned() else {
            return RunOutcome::Failed("нет списка файлов".into());
        };
        if rt.stop_reason() != StopReason::None {
            return stop_outcome(rt);
        }

        // Фаза 2: пул воркеров + тикер прогресса/чекпоинтов.
        let _ = self.set_status(rt, TaskStatus::Running);

        let mut indices: Vec<u32> = slots
            .iter()
            .filter(|s| !matches!(s.status(), FileStatus::Done | FileStatus::AlreadyExists))
            .map(|s| s.idx)
            .collect();
        indices.sort_by(|a, b| slots[*b as usize].size.cmp(&slots[*a as usize].size));
        let queue = Arc::new(Mutex::new(VecDeque::from(indices)));

        let concurrency = rt
            .task_base()
            .options
            .concurrency
            .unwrap_or(self.concurrency())
            .max(1);

        let stop_ticker = CancellationToken::new();
        let ticker = {
            let engine = self.clone();
            let rt = rt.clone();
            let stop = stop_ticker.clone();
            tokio::spawn(async move {
                ticker_loop(engine, rt, stop).await;
            })
        };

        let mut joinset = JoinSet::new();
        for _ in 0..concurrency {
            let engine = self.clone();
            let rt_worker = rt.clone();
            let slots_worker = slots.clone();
            let queue_worker = queue.clone();
            joinset.spawn(async move {
                upload::worker_loop(engine, rt_worker, slots_worker, queue_worker).await;
            });
        }
        while joinset.join_next().await.is_some() {}

        stop_ticker.cancel();
        let _ = ticker.await;

        if rt.stop_reason() != StopReason::None {
            return stop_outcome(rt);
        }

        let not_done = slots
            .iter()
            .filter(|s| !matches!(s.status(), FileStatus::Done | FileStatus::AlreadyExists))
            .count();
        if not_done == 0 {
            RunOutcome::Completed
        } else {
            RunOutcome::Failed(format!("не выгружено файлов: {not_done}"))
        }
    }

    // ---------- Координатор verify-only ----------

    async fn verify_coordinator(self: &Arc<Self>, rt: &Arc<TaskRuntime>) -> RunOutcome {
        let Some(slots) = rt.slots.get().cloned() else {
            return RunOutcome::Failed("нет списка файлов".into());
        };
        rt.status
            .store(task_status_to_u8(TaskStatus::Verifying), Ordering::Relaxed);
        let _ = self.store.upsert_task(&rt.snapshot());
        self.emit(EngineEvent::TaskChanged {
            task_id: rt.task_id().to_string(),
        });

        let concurrency = rt
            .task_base()
            .options
            .concurrency
            .unwrap_or(self.concurrency())
            .max(1);
        // Проверяем только файлы, которые были готовы (Done); недокачанные
        // (Pending/пауза/ошибка) не трогаем — они появятся после докачки.
        let check_idx: Vec<u32> = slots
            .iter()
            .filter(|s| s.status() == FileStatus::Done)
            .map(|s| s.idx)
            .collect();
        if check_idx.is_empty() {
            return RunOutcome::Failed("проверка: нет готовых файлов".into());
        }
        let checked = check_idx.len();
        let all_were_done = checked == slots.len();
        let queue: Arc<Mutex<VecDeque<u32>>> =
            Arc::new(Mutex::new(check_idx.iter().copied().collect()));

        let stop_ticker = CancellationToken::new();
        let ticker = {
            let engine = self.clone();
            let rt = rt.clone();
            let stop = stop_ticker.clone();
            tokio::spawn(async move {
                ticker_loop(engine, rt, stop).await;
            })
        };

        let mut joinset = JoinSet::new();
        for _ in 0..concurrency {
            let engine = self.clone();
            let rt_worker = rt.clone();
            let slots_worker = slots.clone();
            let queue_worker = queue.clone();
            joinset.spawn(async move {
                verify::verify_worker(engine, rt_worker, slots_worker, queue_worker).await;
            });
        }
        while joinset.join_next().await.is_some() {}

        stop_ticker.cancel();
        let _ = ticker.await;

        if rt.stop_reason() != StopReason::None {
            return stop_outcome(rt);
        }

        let mut mismatch = 0usize;
        let mut missing = 0usize;
        for &i in &check_idx {
            let Some(s) = slots.get(i as usize) else {
                continue;
            };
            if s.status() != FileStatus::Done {
                let err = s.error().unwrap_or_default();
                if err.contains("отсутствует") {
                    missing += 1;
                } else {
                    mismatch += 1;
                }
            }
        }
        if mismatch == 0 && missing == 0 {
            if all_were_done {
                RunOutcome::Completed
            } else {
                // Проверили готовые файлы, а задача ещё не докачана — не
                // превращаем её в ошибку: возвращаем «пауза» (можно продолжить).
                RunOutcome::Paused
            }
        } else {
            RunOutcome::Failed(format!(
                "проверка: не совпало хэшей — {mismatch}, отсутствует файлов — {missing}"
            ))
        }
    }

    // ---------- Чекпоинты и завершение ----------

    fn flush_dirty(&self, rt: &Arc<TaskRuntime>) -> CoreResult<()> {
        let Some(slots) = rt.slots.get().cloned() else {
            return Ok(());
        };
        let idxs = rt.drain_dirty();
        if idxs.is_empty() {
            return Ok(());
        }
        let mut entries = Vec::with_capacity(idxs.len());
        for &i in &idxs {
            if let Some(slot) = slots.get(i as usize) {
                entries.push(slot.to_entry(rt.task_id()));
            }
        }
        // Частый чекпоинт прогресса: без fsync (следующий durable-коммит
        // сводки задачи / пауза / завершение зафиксирует данные на диске).
        self.store.upsert_files_relaxed(&entries)?;
        for &i in &idxs {
            if let Some(slot) = slots.get(i as usize) {
                let _ = self.events.send(EngineEvent::FileChanged {
                    task_id: rt.task_id().to_string(),
                    idx: i,
                    status: slot.status(),
                    bytes_done: slot.bytes_done.load(Ordering::Relaxed),
                });
            }
        }
        Ok(())
    }

    async fn finish(&self, rt: &Arc<TaskRuntime>, outcome: RunOutcome) {
        // Воркеры уже завершены (join в координаторе) — файлы закрыты; будим
        // тех, кто ждёт остановки перед удалением файлов задачи.
        rt.stop_active_timer();
        rt.done.cancel();
        if rt.is_removed() {
            // Задачу удалили из списка — в базу ничего не пишем (чекпоинт
            // обхода, если его успел сохранить обход, тоже убираем).
            let _ = self.store.delete_scan_checkpoint(rt.task_id());
            self.tasks
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .remove(rt.task_id());
            return;
        }
        let (status, error) = match outcome {
            RunOutcome::Completed => (TaskStatus::Completed, None),
            RunOutcome::Failed(msg) => (TaskStatus::Failed, Some(msg)),
            RunOutcome::Paused => (TaskStatus::Paused, None),
            RunOutcome::Canceled => (TaskStatus::Canceled, None),
        };

        // Если задачу удалили из реестра (Remove) — в базу ничего не пишем.
        let owns = {
            let mut map = self.tasks.write().unwrap_or_else(|e| e.into_inner());
            match map.get(rt.task_id()) {
                Some(cur) if Arc::ptr_eq(cur, rt) => {
                    map.remove(rt.task_id());
                    true
                }
                _ => false,
            }
        };
        if !owns {
            return;
        }

        if status == TaskStatus::Canceled
            && !rt.task_base().options.keep_part_on_cancel
            && let Some(slots) = rt.slots.get()
        {
            for s in slots.iter() {
                if s.status() != FileStatus::Done {
                    let target = rt.task_base().dest_dir.join(&s.local_rel);
                    let _ = tokio::fs::remove_file(fs_path(&verify::part_path(&target))).await;
                }
            }
        }

        // Финальный статус/ошибка в памяти выставляются только после записи
        // файлов и задачи в Store: наблюдатель, успевший взять Arc<TaskRuntime>
        // до снятия с реестра, не должен увидеть Completed раньше, чем Store
        // получит финальные файлы и счётчики.
        if let Err(e) = self.flush_dirty(rt) {
            tracing::warn!("не удалось сохранить файлы задачи: {e}");
        }
        let mut snap = rt.snapshot();
        snap.status = status;
        snap.error = error.clone();
        if let Err(e) = self.store.upsert_task(&snap) {
            tracing::warn!("не удалось сохранить задачу: {e}");
        }
        rt.status
            .store(task_status_to_u8(status), Ordering::Relaxed);
        *rt.error.lock().unwrap_or_else(|e| e.into_inner()) = error;
        self.emit(EngineEvent::TaskChanged {
            task_id: rt.task_id().to_string(),
        });
        self.emit(EngineEvent::Finished {
            task_id: rt.task_id().to_string(),
            status,
        });
        tracing::info!(task = %rt.task_id(), ?status, "задача завершена");
    }
}

/// Общий родительский каталог локальных путей (для «Папка: …» задачи
/// выгрузки): самый длинный общий префикс компонентов.
fn common_local_root(paths: &[std::path::PathBuf]) -> std::path::PathBuf {
    let dirs: Vec<Vec<std::path::Component<'_>>> = paths
        .iter()
        .map(|p| {
            let d = if std::fs::metadata(fs_path(p))
                .map(|m| m.is_dir())
                .unwrap_or(false)
            {
                p.as_path()
            } else {
                p.parent().unwrap_or(p.as_path())
            };
            d.components().collect()
        })
        .collect();
    let Some(first) = dirs.first() else {
        return std::path::PathBuf::new();
    };
    let mut n = first.len();
    for d in dirs.iter().skip(1) {
        let mut k = 0;
        while k < n && k < d.len() && d[k] == first[k] {
            k += 1;
        }
        n = k;
    }
    first[..n].iter().collect()
}

fn stop_outcome(rt: &TaskRuntime) -> RunOutcome {
    match rt.stop_reason() {
        StopReason::Canceled => RunOutcome::Canceled,
        _ => RunOutcome::Paused,
    }
}

/// Удалить файлы задачи скачивания (готовые и `.part`) и опустевшие папки
/// под `dest_dir`; сама папка скачивания и чужие файлы не трогаются.
fn delete_download_files(dest_dir: &std::path::Path, files: &[FileEntry]) -> u64 {
    let mut deleted = 0u64;
    let mut dirs: Vec<std::path::PathBuf> = Vec::new();
    for f in files {
        // Только относительные пути внутри dest_dir — никаких `..`/корней.
        if f.local_rel.as_os_str().is_empty()
            || !f
                .local_rel
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_)))
        {
            continue;
        }
        if f.status == FileStatus::Skipped {
            // Пользователь выбрал «не скачивать»: файл (и возможный чужой
            // файл с тем же именем) не принадлежит задаче — не трогаем.
            continue;
        }
        let target = dest_dir.join(&f.local_rel);
        let part = verify::part_path(&target);
        let mut touched = false;
        // Готовый файл задачи удаляем только у Done. Для Skipped (пользователь
        // выбрал «не скачивать») и недокачанных итогового файла нет — там может
        // лежать чужой файл с тем же именем, его не трогаем.
        if f.status == FileStatus::Done {
            match std::fs::remove_file(fs_path(&target)) {
                Ok(()) => {
                    deleted += 1;
                    touched = true;
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => {
                    tracing::warn!("не удалось удалить файл {}: {e}", target.display());
                }
            }
        }
        match std::fs::remove_file(fs_path(&part)) {
            Ok(()) => touched = true,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                tracing::warn!("не удалось удалить файл {}: {e}", part.display());
            }
        }
        if touched {
            let mut cur = target.parent();
            while let Some(dir) = cur {
                if dir == dest_dir || !dir.starts_with(dest_dir) {
                    break;
                }
                dirs.push(dir.to_path_buf());
                cur = dir.parent();
            }
        }
    }
    // Сначала самые глубокие папки; непустые remove_dir просто не тронет.
    dirs.sort_by_key(|p| std::cmp::Reverse(p.components().count()));
    dirs.dedup();
    for dir in dirs {
        let _ = std::fs::remove_dir(fs_path(&dir));
    }
    deleted
}

/// Тикер: 4 раза в секунду шлёт прогресс, сбрасывает «грязные» файлы,
/// раз в секунду сохраняет сводку задачи.
/// Разрыв между замерами активного времени, который ещё считаем работой.
/// Больше 30 секунд — сон/зависание, это время не начисляем.
const MAX_ACTIVE_TICK_GAP: Duration = Duration::from_secs(30);

/// Сколько миллисекунд активного времени начислить за интервал.
fn active_gap_ms(dt: Duration) -> u64 {
    if dt > MAX_ACTIVE_TICK_GAP {
        0
    } else {
        dt.as_millis() as u64
    }
}

/// Лёгкий таймер активного времени: только спит и накапливает дельты, без
/// записи в базу. Отдельно от `ticker_loop`, чтобы fsync-чекпоинты не
/// задерживали учёт времени.
async fn active_timer_loop(rt: Arc<TaskRuntime>, stop: CancellationToken) {
    let mut tick = tokio::time::interval(TICK_INTERVAL);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            _ = stop.cancelled() => break,
            _ = tick.tick() => {
                if rt.status() == TaskStatus::Running && !rt.cancel.is_cancelled() {
                    rt.sample_active_timer();
                }
            }
        }
    }
}

async fn ticker_loop(engine: Arc<Engine>, rt: Arc<TaskRuntime>, stop: CancellationToken) {
    let mut tick = tokio::time::interval(TICK_INTERVAL);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut last_bytes = rt.done_bytes.load(Ordering::Relaxed);
    let mut last_t = Instant::now();
    let mut last_persist = Instant::now();

    // Активное время считает отдельный лёгкий таймер (секундомер в TaskRuntime):
    // тикер может надолго застрять на записи чекпоинтов, но на среднюю скорость
    // это больше не влияет.
    let timer_stop = stop.child_token();
    let timer = {
        let rt = rt.clone();
        let stop = timer_stop.clone();
        tokio::spawn(async move {
            active_timer_loop(rt, stop).await;
        })
    };

    loop {
        tokio::select! {
            _ = stop.cancelled() => break,
            _ = tick.tick() => {
                if rt.is_removed() {
                    break;
                }
                let now = Instant::now();
                let done_bytes = rt.done_bytes.load(Ordering::Relaxed);
                let dt_dur = now.duration_since(last_t);
                let dt = dt_dur.as_secs_f64().max(0.001);
                let bps = ((done_bytes.saturating_sub(last_bytes) as f64) / dt) as u64;
                let _ = engine.events.send(EngineEvent::Progress {
                    task_id: rt.task_id().to_string(),
                    status: rt.status(),
                    done_files: rt.done_files.load(Ordering::Relaxed),
                    total_files: rt.total_files.load(Ordering::Relaxed),
                    done_bytes,
                    total_bytes: rt.total_bytes.load(Ordering::Relaxed),
                    bytes_per_sec: bps,
                });
                // Запись в redb — в blocking-пул: fsync не блокирует
                // async-потоки, на которых идут загрузки и хэширование.
                {
                    let eng = engine.clone();
                    let rt2 = rt.clone();
                    match tokio::task::spawn_blocking(move || eng.flush_dirty(&rt2)).await {
                        Ok(Ok(())) => {}
                        Ok(Err(e)) => tracing::warn!("чекпоинт файлов: {e}"),
                        Err(e) => tracing::warn!("чекпоинт файлов: {e}"),
                    }
                }
                if now.duration_since(last_persist) >= TASK_PERSIST_INTERVAL {
                    // active_ms должен попасть в базу не позже секундного
                    // чекпоинта, даже если с прошлой записи изменилось только оно.
                    let eng = engine.clone();
                    let rt2 = rt.clone();
                    match tokio::task::spawn_blocking(move || {
                        eng.store.upsert_task(&rt2.snapshot())
                    })
                    .await
                    {
                        Ok(Ok(())) => {}
                        Ok(Err(e)) => tracing::warn!("чекпоинт задачи: {e}"),
                        Err(e) => tracing::warn!("чекпоинт задачи: {e}"),
                    }
                    last_persist = now;
                }
                last_bytes = done_bytes;
                last_t = now;
            }
        }
    }
    timer_stop.cancel();
    let _ = timer.await;
}

#[cfg(test)]
mod auto_rescan_schedule_tests {
    use super::*;

    #[test]
    fn jitter_is_deterministic_and_within_bounds() {
        for id in ["a", "task-1", "task-2", "очень-длинный-id"] {
            let j1 = auto_rescan_jitter_secs(id, 1_000, 30);
            let j2 = auto_rescan_jitter_secs(id, 1_000, 30);
            assert_eq!(j1, j2);
            assert!((-30..=30).contains(&j1), "{id}: {j1}");
        }
        let values: std::collections::HashSet<i64> = (0..20)
            .map(|i| auto_rescan_jitter_secs(&format!("task-{i}"), 1_000, 30))
            .collect();
        assert!(
            values.len() > 1,
            "джиттер должен различаться у разных задач"
        );
        assert_eq!(auto_rescan_jitter_secs("a", 1_000, 0), 0);
    }

    #[test]
    fn active_gap_skips_sleep_and_counts_work() {
        assert_eq!(active_gap_ms(Duration::from_millis(250)), 250);
        assert_eq!(
            active_gap_ms(Duration::from_millis(8_000)),
            8_000,
            "длинный рабочий интервал не должен терять активное время"
        );
        assert_eq!(active_gap_ms(Duration::from_secs(31)), 0, "сон больше 30 с");
        assert_eq!(active_gap_ms(Duration::from_secs(30)), 30_000);
    }

    #[test]
    fn next_at_uses_interval_and_jitter_for_short_scan() {
        let now = 10_000;
        let next = auto_rescan_next_at("task", now, 15, Duration::from_secs(1));
        let delta = next - now;
        assert!((810..=990).contains(&delta), "15 мин ±10%: {delta}");
    }

    #[test]
    fn next_at_adds_adaptive_pause_for_long_scan() {
        let now = 10_000;
        // Интервал 1 мин, но обход шёл 90 с: следующая проверка не раньше
        // чем через 180 с ± 10%, а не сразу после окончания.
        let next = auto_rescan_next_at("big-folder", now, 1, Duration::from_secs(90));
        let delta = next - now;
        assert!((162..=198).contains(&delta), "адаптивная пауза: {delta}");
    }

    #[test]
    fn next_at_caps_jitter_for_long_interval() {
        let now = 10_000;
        let next = auto_rescan_next_at("task", now, 1440, Duration::ZERO);
        let delta = next - now;
        assert!(
            (86_100..=86_700).contains(&delta),
            "сутки ± 5 минут: {delta}"
        );
    }
}
