//! Служебный старт GUI: один экземпляр на папку данных, окно ошибки
//! запуска (в release нет консоли) и запись паники в `logs\crash.log`.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use yd_core::AppPaths;

/// Ошибка проверки единственного экземпляра.
#[derive(Debug)]
pub(crate) enum InstanceError {
    AlreadyRunning,
    Os(String),
}

/// Держит именованный мьютекс, пока жив процесс (Drop закрывает дескриптор).
pub(crate) struct InstanceGuard {
    #[cfg(windows)]
    handle: windows_sys::Win32::Foundation::HANDLE,
}

#[cfg(windows)]
unsafe impl Send for InstanceGuard {}

/// Имя мьютекса для папки данных: `Local\YadirustData_<hash>` (в Windows
/// путь приводится к нижнему регистру — одна папка = один экземпляр).
fn mutex_name(paths: &AppPaths) -> String {
    let abs = std::path::absolute(&paths.data_dir).unwrap_or_else(|_| paths.data_dir.clone());
    let mut key = abs.to_string_lossy().replace('/', "\\");
    if cfg!(windows) {
        key = key.to_lowercase();
    }
    // FNV-1a 64: стабильный хеш (не зависит от версии Rust), чтобы старая и
    // новая сборка программы одинаково узнавали запущенный экземпляр.
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in key.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("Local\\YadirustData_{h:016x}")
}

/// Захватить мьютекс единственного экземпляра для папки данных.
/// `AlreadyRunning` — Yadirust уже запущен на эту же папку.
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
        let _ = paths;
        Ok(InstanceGuard {})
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

fn timestamp() -> String {
    chrono::Local::now()
        .format("%Y-%m-%d %H:%M:%S%.3f")
        .to_string()
}

/// Дописать строку в файл внутри папки logs (папка создаётся при надобности).
fn log_line(logs_dir: &Path, file: &str, line: &str) {
    let _ = std::fs::create_dir_all(logs_dir);
    let path = logs_dir.join(file);
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "{line}");
    }
}

/// Записать строку в `logs\startup.log` (ошибки запуска/фоновых сервисов).
pub(crate) fn log_startup(logs_dir: &Path, msg: &str) {
    log_line(logs_dir, "startup.log", &format!("[{}] {msg}", timestamp()));
}

/// Окно с сообщением (MessageBoxW). `YADIRUST_NO_DIALOG=1` подавляет окна
/// (автотесты/скрипты), чтобы процесс не ждал нажатия кнопки.
fn dialog(title: &str, text: &str, error: bool) {
    if std::env::var_os("YADIRUST_NO_DIALOG").is_some() {
        return;
    }
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            MB_ICONERROR, MB_ICONINFORMATION, MB_OK, MB_SETFOREGROUND, MessageBoxW,
        };
        let mut flags: u32 = MB_OK | MB_SETFOREGROUND;
        flags |= if error { MB_ICONERROR } else { MB_ICONINFORMATION };
        let title_w: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
        let text_w: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        MessageBoxW(
            std::ptr::null_mut(),
            text_w.as_ptr(),
            title_w.as_ptr(),
            flags,
        );
    }
    #[cfg(not(windows))]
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
    let msg = "Yadirust уже запущен.\n\nВторой экземпляр не нужен: окно программы уже открыто (или предыдущий процесс ещё завершается). Если окна не видно — посмотрите значок на панели задач или завершите процесс yadirust в диспетчере задач.";
    log_startup(logs_dir, "второй экземпляр: Yadirust уже запущен");
    eprintln!("Yadirust уже запущен");
    dialog("Yadirust уже запущен", msg, false);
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
    use super::{acquire_instance, log_panic, log_startup, mutex_name, InstanceError};
    use yd_core::AppPaths;

    fn unique_dir(tag: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "yadirust-{tag}-{}-{nanos}",
            std::process::id()
        ))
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

    #[test]
    fn mutex_name_ignores_windows_case() {
        let a = AppPaths::with_data_dir("C:\\Temp\\YadirustCaseTest");
        let b = AppPaths::with_data_dir("c:\\temp\\yadirustcasetest");
        if cfg!(windows) {
            assert_eq!(mutex_name(&a), mutex_name(&b));
        } else {
            assert!(!mutex_name(&a).is_empty());
        }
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
}
