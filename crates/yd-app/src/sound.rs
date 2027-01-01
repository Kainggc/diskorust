//! Звуковое уведомление о завершении задачи или ошибке.
//!
//! Свой файл (WAV, MP3, OGG/Vorbis, FLAC, M4A/AAC) декодируется и играется
//! через `rodio` + `symphonia` в отдельном фоновом потоке: UI-поток не ждёт
//! открытия аудиоустройства и окончания звука. Формат определяется по
//! содержимому файла. Если файл не задан, не открылся, не декодировался или
//! аудиоустройство недоступно — системный `MessageBeep` (разный для успеха и
//! ошибки).

use rodio::{Decoder, DeviceSinkBuilder, Player};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::time::Duration;

/// Запрос на проигрывание: свой файл либо системный сигнал.
struct SoundRequest {
    error: bool,
    path: Option<PathBuf>,
}

/// Чем закончилось проигрывание файла в фоновом потоке.
enum PlayOutcome {
    Finished,
    Interrupted(SoundRequest),
    Failed,
}

static SOUND_TX: OnceLock<Sender<SoundRequest>> = OnceLock::new();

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

/// Сыграть уведомление: свой файл, а при его отсутствии/ошибке — системный
/// звук (разный для успеха и ошибки). Не блокирует вызывающий поток.
pub(crate) fn play_notification(error: bool, custom: Option<&Path>) {
    let request = SoundRequest {
        error,
        path: custom.map(Path::to_path_buf),
    };
    let sender = SOUND_TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel();
        // Если поток не запустился, rx уже отброшен и send ниже вернёт ошибку.
        let _ = std::thread::Builder::new()
            .name("diskorust-sound".to_string())
            .spawn(move || sound_worker(rx));
        tx
    });
    if sender.send(request).is_err() {
        beep(error);
    }
}

/// Фоновый поток звука: последовательно выполняет запросы; новый запрос во
/// время долгого звука прерывает предыдущий (как `PlaySoundW` раньше).
fn sound_worker(rx: Receiver<SoundRequest>) {
    let mut next = rx.recv();
    loop {
        let request = match next {
            Ok(request) => request,
            Err(_) => return,
        };
        let SoundRequest { error, path } = request;
        next = match path.as_deref() {
            Some(path) => match play_file(path, &rx) {
                PlayOutcome::Interrupted(request) => Ok(request),
                PlayOutcome::Finished => rx.recv(),
                PlayOutcome::Failed => {
                    beep(error);
                    rx.recv()
                }
            },
            None => {
                beep(error);
                rx.recv()
            }
        };
    }
}

/// Открыть и проиграть файл. Блокирует только фоновый поток звука.
fn play_file(path: &Path, rx: &Receiver<SoundRequest>) -> PlayOutcome {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(_) => return PlayOutcome::Failed,
    };
    let decoder = match Decoder::try_from(file) {
        Ok(decoder) => decoder,
        Err(_) => return PlayOutcome::Failed,
    };
    let mut stream = match DeviceSinkBuilder::open_default_sink() {
        Ok(stream) => stream,
        Err(_) => return PlayOutcome::Failed,
    };
    // Поток закрывается после каждого звука штатно — не пишем предупреждение
    // rodio об остановке воспроизведения при drop.
    stream.log_on_drop(false);
    let player = Player::connect_new(stream.mixer());
    player.append(decoder);
    loop {
        if player.empty() {
            return PlayOutcome::Finished;
        }
        match rx.try_recv() {
            Ok(request) => {
                player.stop();
                return PlayOutcome::Interrupted(request);
            }
            Err(TryRecvError::Empty) => std::thread::sleep(Duration::from_millis(5)),
            Err(TryRecvError::Disconnected) => {
                player.sleep_until_end();
                return PlayOutcome::Finished;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rodio::Source;

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("testdata")
            .join("sound")
            .join(name)
    }

    #[test]
    fn rodio_decodes_supported_sound_formats() {
        for name in [
            "sample.wav",
            "sample.mp3",
            "sample.ogg",
            "sample.flac",
            "sample.m4a",
            "sample.aac",
        ] {
            let path = fixture(name);
            let file = File::open(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            let decoder = Decoder::try_from(file)
                .unwrap_or_else(|e| panic!("{name}: декодирование не удалось: {e}"));
            assert!(decoder.sample_rate().get() > 0, "{name}: частота звука");
            assert!(decoder.channels().get() > 0, "{name}: число каналов");
            assert!(decoder.take(1024).count() > 0, "{name}: нет сэмплов");
        }
    }
}
