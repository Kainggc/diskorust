//! Звуковое уведомление о завершении задачи или ошибке (Windows / macOS).
//!
//! - Windows: свой WAV через `PlaySoundW` (асинхронно), системный `MessageBeep`.
//! - macOS: свой аудиофайл (`.wav`, `.aiff`, `.caf`, `.mp3`, `.m4a`) или
//!   системные звуки `/System/Library/Sounds/{Glass,Basso}.aiff` через `/usr/bin/afplay`
//!   в фоновом потоке (без блокировки UI и без зомби-процессов).

use std::path::Path;

#[cfg(windows)]
fn play_custom(path: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_FILENAME, SND_NODEFAULT};
    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let ok = unsafe {
        PlaySoundW(
            wide.as_ptr(),
            std::ptr::null_mut(),
            SND_FILENAME | SND_ASYNC | SND_NODEFAULT,
        )
    };
    ok != 0
}

#[cfg(target_os = "macos")]
fn spawn_afplay(path: std::path::PathBuf) -> bool {
    if !path.is_file() {
        return false;
    }
    let Ok(mut child) = std::process::Command::new("/usr/bin/afplay")
        .arg(&path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    else {
        return false;
    };
    // Дожидаемся завершения в лёгком потоке, чтобы не оставлять zombie-процессы.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    true
}

#[cfg(target_os = "macos")]
fn play_custom(path: &Path) -> bool {
    spawn_afplay(path.to_path_buf())
}

#[cfg(all(not(windows), not(target_os = "macos")))]
fn play_custom(_path: &Path) -> bool {
    false
}

#[cfg(windows)]
fn beep(error: bool) {
    use windows_sys::Win32::System::Diagnostics::Debug::MessageBeep;
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONASTERISK, MB_ICONHAND};
    unsafe {
        MessageBeep(if error { MB_ICONHAND } else { MB_ICONASTERISK });
    }
}

#[cfg(target_os = "macos")]
fn beep(error: bool) {
    let sys_sound = if error {
        "/System/Library/Sounds/Basso.aiff"
    } else {
        "/System/Library/Sounds/Glass.aiff"
    };
    let _ = spawn_afplay(std::path::PathBuf::from(sys_sound));
}

#[cfg(all(not(windows), not(target_os = "macos")))]
fn beep(_error: bool) {}

/// Сыграть уведомление: свой файл звука, а при его отсутствии/ошибке — системный
/// звук (разный для успеха и ошибки).
pub(crate) fn play_notification(error: bool, custom: Option<&Path>) {
    if let Some(path) = custom
        && play_custom(path)
    {
        return;
    }
    beep(error);
}
