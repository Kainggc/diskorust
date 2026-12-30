//! Служебный старт GUI: один экземпляр на папку данных, окно ошибки
//! запуска (в release нет консоли) и запись паники в `logs\crash.log`.

use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use yd_core::{AppPaths, fs_path};

/// Активный файл журнала в `logs\` рядом с программой.
const LOG_FILE: &str = "diskorust.log";
/// Префикс архивных файлов: `diskorust-YYYY-MM-DD.log`.
const LOG_ARCHIVE_PREFIX: &str = "diskorust-";
/// Сколько дневных архивов журнала хранить (не считая активного файла).
const MAX_LOG_ARCHIVES: usize = 7;
/// Фильтр по умолчанию: свои крейты — `info`, остальные — `warn`; `RUST_LOG`
/// переопределяет (например, `RUST_LOG=debug`).
const DEFAULT_LOG_FILTER: &str =
    "warn,diskorust=info,yd_app=info,yd_engine=info,yd_service=info,yd_api=info,yd_core=info";

/// Ошибка проверки единственного экземпляра.
#[derive(Debug)]
pub(crate) enum InstanceError {
    AlreadyRunning,
    Os(String),
}

/// Держит блокировку единственного экземпляра, пока жив процесс:
/// на Windows — именованный мьютекс, на macOS/Unix — файловый `flock` в папке данных.
pub(crate) struct InstanceGuard {
    #[cfg(windows)]
    handle: windows_sys::Win32::Foundation::HANDLE,
    #[cfg(not(windows))]
    _lock_file: std::fs::File,
}

#[cfg(windows)]
unsafe impl Send for InstanceGuard {}

/// Имя мьютекса для папки данных: `Local\DiskorustData_<hash>` (в Windows
/// путь приводится к нижнему регистру — одна папка = один экземпляр).
#[cfg(windows)]
fn mutex_name(paths: &AppPaths) -> String {
    let abs = std::path::absolute(&paths.data_dir).unwrap_or_else(|_| paths.data_dir.clone());
    let key = abs.to_string_lossy().replace('/', "\\").to_lowercase();
    // FNV-1a 64: стабильный хеш (не зависит от версии Rust), чтобы старая и
    // новая сборка программы одинаково узнавали запущенный экземпляр.
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in key.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("Local\\DiskorustData_{h:016x}")
}

/// Захватить блокировку единственного экземпляра для папки данных.
/// `AlreadyRunning` — Diskorust уже запущен на эту же папку.
pub(crate) fn acquire_instance(paths: &AppPaths) -> Result<InstanceGuard, InstanceError> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError};
        use windows_sys::Win32::System::Threading::CreateMutexW;
        let name = mutex_name(paths);
        let name_w: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        let handle = unsafe { CreateMutexW(std::ptr::null(), 0, name_w.as_ptr()) };
        if handle.is_null() {
            return Err(InstanceError::Os(format!(
                "CreateMutexW: {}",
                std::io::Error::last_os_error()
            )));
        }
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            unsafe { CloseHandle(handle) };
            return Err(InstanceError::AlreadyRunning);
        }
        Ok(InstanceGuard { handle })
    }
    #[cfg(not(windows))]
    {
        std::fs::create_dir_all(&paths.data_dir)
            .map_err(|e| InstanceError::Os(format!("create_dir_all: {e}")))?;
        let lock_path = paths.data_dir.join(".diskorust.lock");
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(&lock_path)
            .map_err(|e| InstanceError::Os(format!("open lock {}: {e}", lock_path.display())))?;
        match file.try_lock() {
            Ok(()) => Ok(InstanceGuard { _lock_file: file }),
            Err(std::fs::TryLockError::WouldBlock) => Err(InstanceError::AlreadyRunning),
            Err(std::fs::TryLockError::Error(e)) => {
                Err(InstanceError::Os(format!("try_lock: {e}")))
            }
        }
    }
}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.handle);
        }
    }
}

/// Текущее локальное время (при недоступности пояса — UTC).
fn local_now() -> time::OffsetDateTime {
    time::OffsetDateTime::now_local().unwrap_or_else(|_| time::OffsetDateTime::now_utc())
}

fn local_offset() -> time::UtcOffset {
    time::UtcOffset::current_local_offset().unwrap_or(time::UtcOffset::UTC)
}

fn date_of(dt: &time::OffsetDateTime) -> String {
    format!(
        "{:04}-{:02}-{:02}",
        dt.year(),
        u8::from(dt.month()),
        dt.day()
    )
}

/// Время ЧЧ:ММ:СС для журнала GUI (без chrono: крейт unmaintained).
pub(crate) fn format_local_hms() -> String {
    let now = local_now();
    format!("{:02}:{:02}:{:02}", now.hour(), now.minute(), now.second())
}

fn timestamp() -> String {
    let now = local_now();
    format!(
        "{} {:02}:{:02}:{:02}.{:03}",
        date_of(&now),
        now.hour(),
        now.minute(),
        now.second(),
        now.millisecond()
    )
}

/// Дописать строку в файл внутри папки logs (папка создаётся при надобности).
fn log_line(logs_dir: &Path, file: &str, line: &str) {
    let _ = std::fs::create_dir_all(fs_path(logs_dir));
    let path = logs_dir.join(file);
    if let Ok(mut f) = OpenOptions::new()
        .create(true)
        .append(true)
        .open(fs_path(&path))
    {
        let _ = writeln!(f, "{line}");
    }
}

/// Записать строку в `logs\startup.log` (ошибки запуска/фоновых сервисов).
pub(crate) fn log_startup(logs_dir: &Path, msg: &str) {
    log_line(logs_dir, "startup.log", &format!("[{}] {msg}", timestamp()));
}

/// Окно с сообщением (MessageBoxW). `DISKORUST_NO_DIALOG=1` подавляет окна
/// (автотесты/скрипты), чтобы процесс не ждал нажатия кнопки.
fn dialog(title: &str, text: &str, error: bool) {
    if std::env::var_os("DISKORUST_NO_DIALOG").is_some() {
        return;
    }
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            MB_ICONERROR, MB_ICONINFORMATION, MB_OK, MB_SETFOREGROUND, MessageBoxW,
        };
        let mut flags: u32 = MB_OK | MB_SETFOREGROUND;
        flags |= if error {
            MB_ICONERROR
        } else {
            MB_ICONINFORMATION
        };
        let title_w: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
        let text_w: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        MessageBoxW(
            std::ptr::null_mut(),
            text_w.as_ptr(),
            title_w.as_ptr(),
            flags,
        );
    }
    #[cfg(target_os = "macos")]
    {
        let level = if error {
            rfd::MessageLevel::Error
        } else {
            rfd::MessageLevel::Info
        };
        let _ = rfd::MessageDialog::new()
            .set_level(level)
            .set_title(title)
            .set_description(text)
            .set_buttons(rfd::MessageButtons::Ok)
            .show();
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        let _ = error;
        eprintln!("{title}: {text}");
    }
}

/// Фатальная ошибка запуска: окно ошибки + запись в `logs\startup.log`.
/// В release консоли нет, поэтому окно — единственный видимый пользователю канал.
pub(crate) fn fail_startup(logs_dir: &Path, title: &str, msg: &str) {
    log_startup(logs_dir, &format!("{title}: {}", msg.replace('\n', " ")));
    eprintln!("{title}: {msg}");
    dialog(title, msg, true);
}

/// Второй экземпляр: поясняющее окно и запись в `logs\startup.log`.
pub(crate) fn already_running(logs_dir: &Path) {
    let msg = if cfg!(target_os = "macos") {
        "Diskorust уже запущен.\n\nВторой экземпляр не нужен: окно программы уже открыто (или предыдущий процесс ещё завершается). Если окна не видно — посмотрите значок в Dock или завершите процесс diskorust в «Мониторинге системы»."
    } else {
        "Diskorust уже запущен.\n\nВторой экземпляр не нужен: окно программы уже открыто (или предыдущий процесс ещё завершается). Если окна не видно — посмотрите значок на панели задач или завершите процесс diskorust в диспетчере задач."
    };
    log_startup(logs_dir, "второй экземпляр: Diskorust уже запущен");
    eprintln!("Diskorust уже запущен");
    dialog("Diskorust уже запущен", msg, false);
}

fn local_day() -> String {
    date_of(&local_now())
}

/// Удалить самые старые дневные архивы, оставив не больше `max_archives`.
fn prune_log_archives(dir: &Path, max_archives: usize) {
    if max_archives == 0 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(fs_path(dir)) else {
        return;
    };
    let mut files: Vec<PathBuf> = rd
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.starts_with(LOG_ARCHIVE_PREFIX) && n.ends_with(".log"))
                .unwrap_or(false)
        })
        .collect();
    if files.len() <= max_archives {
        return;
    }
    files.sort();
    let drop_count = files.len() - max_archives;
    for p in files.into_iter().take(drop_count) {
        let _ = std::fs::remove_file(fs_path(&p));
    }
}

/// Перенести активный `diskorust.log` в архив `diskorust-<day>.log`.
/// Если архив за этот день уже есть — дописать в него, чтобы не потерять
/// записи; после архивации старые архивы подчищаются.
fn archive_active_log(dir: &Path, day: &str, max_archives: usize) {
    let active = dir.join(LOG_FILE);
    if std::fs::metadata(fs_path(&active)).is_ok() {
        let archive = dir.join(format!("{LOG_ARCHIVE_PREFIX}{day}.log"));
        if std::fs::metadata(fs_path(&archive)).is_ok() {
            if let Ok(mut src) = std::fs::File::open(fs_path(&active))
                && let Ok(mut dst) = OpenOptions::new().append(true).open(fs_path(&archive))
            {
                let _ = io::copy(&mut src, &mut dst);
                drop(dst);
                drop(src);
                let _ = std::fs::remove_file(fs_path(&active));
            }
        } else {
            let _ = std::fs::rename(fs_path(&active), fs_path(&archive));
        }
    }
    prune_log_archives(dir, max_archives);
}

/// Если активный файл остался от прошлого дня — отправить его в архив,
/// чтобы новый запуск начал свежий `diskorust.log`.
fn rotate_stale_active(dir: &Path, today: &str, max_archives: usize) {
    let active = dir.join(LOG_FILE);
    let Ok(meta) = std::fs::metadata(fs_path(&active)) else {
        return;
    };
    let day = meta
        .modified()
        .ok()
        .map(|t| {
            let dt = time::OffsetDateTime::from(t).to_offset(local_offset());
            date_of(&dt)
        })
        .unwrap_or_else(|| today.to_string());
    if day != today {
        archive_active_log(dir, &day, max_archives);
    }
}

/// Писатель журнала в `logs\diskorust.log` с ротацией по локальной дате:
/// при смене дня активный файл уходит в `diskorust-YYYY-MM-DD.log`.
/// Создание каталога и файла — ленивое, ошибки отдаются в `io::Error`
/// (non-blocking поток tracing-appender их игнорирует, приложение не падает).
struct DailyRotatingWriter {
    dir: PathBuf,
    day: String,
    file: Option<std::fs::File>,
}

impl DailyRotatingWriter {
    fn new(dir: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(fs_path(&dir));
        let day = local_day();
        rotate_stale_active(&dir, &day, MAX_LOG_ARCHIVES);
        Self {
            dir,
            day,
            file: None,
        }
    }

    fn ensure_day(&mut self) -> io::Result<()> {
        let today = local_day();
        if today != self.day {
            if let Some(mut f) = self.file.take() {
                let _ = f.flush();
            }
            archive_active_log(&self.dir, &self.day, MAX_LOG_ARCHIVES);
            self.day = today;
        }
        if self.file.is_none() {
            let _ = std::fs::create_dir_all(fs_path(&self.dir));
            let path = self.dir.join(LOG_FILE);
            self.file = Some(
                OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(fs_path(&path))?,
            );
        }
        Ok(())
    }
}

impl Write for DailyRotatingWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        self.ensure_day()?;
        match self.file.as_mut() {
            Some(f) => f.write(buf),
            None => Err(io::Error::other("журнал не открыт")),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self.file.as_mut() {
            Some(f) => f.flush(),
            None => Ok(()),
        }
    }
}

/// Инициализировать файловый журнал `logs\diskorust.log` (tracing-subscriber +
/// неблокирующий писатель tracing-appender). Возвращённый guard надо держать
/// до конца `main`: при его сбросе буфер дописывается в файл. Если глобальный
/// подписчик уже установлен, возвращает `None` (приложение не падает).
pub(crate) fn init_logging(logs_dir: &Path) -> Option<tracing_appender::non_blocking::WorkerGuard> {
    let _ = std::fs::create_dir_all(fs_path(logs_dir));
    let writer = DailyRotatingWriter::new(logs_dir.to_path_buf());
    let (non_blocking, guard) = tracing_appender::non_blocking(writer);
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(DEFAULT_LOG_FILTER));
    let ok = tracing_subscriber::fmt()
        .with_writer(non_blocking)
        .with_ansi(false)
        .with_env_filter(filter)
        .try_init()
        .is_ok();
    if ok { Some(guard) } else { None }
}

/// Строка panic-записи (отдельно для теста).
fn panic_line(thread: &str, location: &str, msg: &str) -> String {
    format!("[{}] PANIC [{thread}] {location}: {msg}", timestamp())
}

/// Записать панику в `logs\crash.log`.
fn log_panic(logs_dir: &Path, thread: &str, location: &str, msg: &str) {
    log_line(logs_dir, "crash.log", &panic_line(thread, location, msg));
}

/// Установить хук паники: любая паника пишется в `logs\crash.log`
/// (в release сообщение о панике иначе нигде не увидеть), затем вызывается
/// прежний хук (в debug он печатает в stderr).
pub(crate) fn install_panic_hook(logs_dir: PathBuf) {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let msg = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "неизвестная ошибка (panic)".to_string()
        };
        let loc = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "адрес неизвестен".to_string());
        let thread = std::thread::current()
            .name()
            .unwrap_or("<без имени>")
            .to_string();
        log_panic(&logs_dir, &thread, &loc, &msg);
        prev(info);
    }));
}

#[cfg(test)]
mod tests {
    #[cfg(windows)]
    use super::mutex_name;
    use super::{
        DailyRotatingWriter, InstanceError, acquire_instance, archive_active_log, init_logging,
        log_panic, log_startup,
    };
    use std::io::Write;
    use yd_core::AppPaths;

    fn unique_dir(tag: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("diskorust-{tag}-{}-{nanos}", std::process::id()))
    }

    #[test]
    fn single_instance_mutex_is_exclusive_per_data_dir() {
        let dir = unique_dir("instance");
        std::fs::create_dir_all(&dir).unwrap();
        let paths = AppPaths::with_data_dir(&dir);
        let first = acquire_instance(&paths).expect("первый экземпляр захватывает мьютекс");
        match acquire_instance(&paths) {
            Err(InstanceError::AlreadyRunning) => {}
            Ok(_) => panic!("второй экземпляр не должен захватывать мьютекс"),
            Err(e) => panic!("неожиданная ошибка: {e:?}"),
        }
        drop(first);
        let again = acquire_instance(&paths).expect("после закрытия мьютекс свободен");
        drop(again);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn mutex_name_ignores_windows_case() {
        let a = AppPaths::with_data_dir("C:\\Temp\\DiskorustCaseTest");
        let b = AppPaths::with_data_dir("c:\\temp\\diskorustcasetest");
        assert_eq!(mutex_name(&a), mutex_name(&b));
    }

    #[test]
    fn startup_and_panic_logs_are_written() {
        let dir = unique_dir("logs");
        let logs = dir.join("logs");
        log_startup(&logs, "ошибка запуска (тест)");
        log_panic(&logs, "main", "src/main.rs:1:2", "бум (тест)");
        let startup = std::fs::read_to_string(logs.join("startup.log")).unwrap();
        let crash = std::fs::read_to_string(logs.join("crash.log")).unwrap();
        assert!(startup.contains("ошибка запуска (тест)"), "{startup}");
        assert!(crash.contains("PANIC"), "{crash}");
        assert!(crash.contains("src/main.rs:1:2"), "{crash}");
        assert!(crash.contains("бум (тест)"), "{crash}");
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn log_writer_keeps_active_name_and_rotates_by_day() {
        let dir = unique_dir("rotate");
        std::fs::create_dir_all(&dir).unwrap();

        let mut w = DailyRotatingWriter::new(dir.clone());
        w.write_all("строка один\n".as_bytes()).unwrap();
        w.flush().unwrap();
        drop(w);
        let active = dir.join("diskorust.log");
        assert!(active.exists(), "активный файл должен быть diskorust.log");
        assert_eq!(std::fs::read_to_string(&active).unwrap(), "строка один\n");

        archive_active_log(&dir, "2000-01-01", 7);
        assert!(!active.exists(), "старый активный файл уходит в архив");
        let archived = dir.join("diskorust-2000-01-01.log");
        assert_eq!(std::fs::read_to_string(&archived).unwrap(), "строка один\n");

        let mut w2 = DailyRotatingWriter::new(dir.clone());
        w2.write_all("строка два\n".as_bytes()).unwrap();
        w2.flush().unwrap();
        drop(w2);
        assert_eq!(std::fs::read_to_string(&active).unwrap(), "строка два\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn log_archives_are_limited_to_seven() {
        let dir = unique_dir("prune");
        std::fs::create_dir_all(&dir).unwrap();
        for i in 1..=9 {
            std::fs::write(dir.join(format!("diskorust-2026-01-{i:02}.log")), "x").unwrap();
        }
        std::fs::write(dir.join("diskorust.log"), "active").unwrap();
        archive_active_log(&dir, "2026-01-10", 7);
        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
            .collect();
        names.sort();
        assert_eq!(names.len(), 7, "архивов: {names:?}");
        assert!(!names.contains(&"diskorust-2026-01-01.log".to_string()));
        assert!(names.contains(&"diskorust-2026-01-10.log".to_string()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tracing_writes_to_diskorust_log() {
        let dir = unique_dir("trace");
        let logs = dir.join("logs");
        let guard = init_logging(&logs);
        tracing::info!(task = "t1", "тестовая запись журнала");
        drop(guard);
        std::thread::sleep(std::time::Duration::from_millis(150));
        let text = std::fs::read_to_string(logs.join("diskorust.log")).unwrap_or_default();
        assert!(text.contains("тестовая запись журнала"), "журнал: {text:?}");
        assert!(text.contains("INFO"), "уровень в журнале: {text:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
