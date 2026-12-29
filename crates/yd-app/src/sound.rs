//! Звуковое уведомление о завершении задачи или ошибке (Windows).
//!
//! Свой звук — WAV-файл через `PlaySoundW` (асинхронно, без блокировки
//! UI-потока). Если файл не задан или не воспроизвёлся — системный
//! `MessageBeep`: для успеха и ошибки разные тона.

use std::path::Path;

#[cfg(windows)]
fn play_wav(path: &Path) -> bool {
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

#[cfg(not(windows))]
fn play_wav(_path: &Path) -> bool {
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

#[cfg(not(windows))]
fn beep(_error: bool) {}

/// Сыграть уведомление: свой WAV, а при его отсутствии/ошибке — системный
/// звук (разный для успеха и ошибки).
pub(crate) fn play_notification(error: bool, custom: Option<&Path>) {
    if let Some(path) = custom
        && play_wav(path)
    {
        return;
    }
    beep(error);
}
