//! Звуковое уведомление о завершении задачи или ошибке.
//!
//! Свой файл (WAV, MP3, OGG/Vorbis, FLAC, M4A/AAC) декодируется и играется
//! через `rodio` + `symphonia` в отдельном фоновом потоке: UI-поток не ждёт
//! открытия аудиоустройства и окончания звука. Формат определяется по
//! содержимому файла. Если файл не задан, не открылся, не декодировался или
//! аудиоустройство недоступно — системный `MessageBeep` (разный для успеха и
//! ошибки).
//!
//! Во время воспроизведения своего файла состояние `PLAYING` публикуется в
//! канал для GUI: по нему в шапке показывается кнопка «Выключить звук».

use rodio::{Decoder, DeviceSinkBuilder, Player};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

/// Запрос на проигрывание: свой файл либо системный сигнал.
struct SoundRequest {
    error: bool,
    path: Option<PathBuf>,
}

/// Команда фоновому потоку звука.
enum SoundCommand {
    Play(SoundRequest),
    Stop,
}

/// Чем закончилось проигрывание файла в фоновом потоке.
enum PlayOutcome {
    Finished,
    Interrupted(SoundRequest),
    Stopped,
    Failed,
}

static SOUND_TX: OnceLock<Sender<SoundCommand>> = OnceLock::new();
static PLAYING: AtomicBool = AtomicBool::new(false);
/// Подписчики на смену состояния «звук играет» (GUI). Обычно один.
static STATE_SUBSCRIBERS: OnceLock<Mutex<Vec<tokio::sync::mpsc::UnboundedSender<bool>>>> =
    OnceLock::new();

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

/// Подписаться на изменение состояния «звук уведомления сейчас играет».
pub(crate) fn subscribe() -> tokio::sync::mpsc::UnboundedReceiver<bool> {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    // Подписка и смена состояния — под одним мьютексом: иначе переход в
    // «играет» между чтением PLAYING и добавлением подписчика терялся бы.
    let mut subscribers = STATE_SUBSCRIBERS
        .get_or_init(|| Mutex::new(Vec::new()))
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    subscribers.push(tx.clone());
    if PLAYING.load(Ordering::SeqCst) {
        let _ = tx.send(true);
    }
    rx
}

fn set_playing(playing: bool) {
    let mut subscribers = STATE_SUBSCRIBERS
        .get_or_init(|| Mutex::new(Vec::new()))
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if PLAYING.swap(playing, Ordering::SeqCst) != playing {
        subscribers.retain(|tx| tx.send(playing).is_ok());
    }
}

/// Сейчас играет свой файл уведомления.
#[cfg(test)]
pub(crate) fn is_playing() -> bool {
    PLAYING.load(Ordering::SeqCst)
}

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
    if sender.send(SoundCommand::Play(request)).is_err() {
        set_playing(false);
        beep(error);
    }
}

/// Остановить играющее уведомление (кнопка «Выключить звук» в шапке).
pub(crate) fn stop_notification() {
    let Some(sender) = SOUND_TX.get() else {
        return;
    };
    if sender.send(SoundCommand::Stop).is_err() {
        set_playing(false);
    }
}

/// Фоновый поток звука: последовательно выполняет запросы; новый запрос во
/// время долгого звука прерывает предыдущий (как `PlaySoundW` раньше).
fn sound_worker(rx: Receiver<SoundCommand>) {
    let mut next = rx.recv();
    loop {
        let command = match next {
            Ok(command) => command,
            Err(_) => {
                set_playing(false);
                return;
            }
        };
        next = match command {
            SoundCommand::Stop => {
                set_playing(false);
                rx.recv()
            }
            SoundCommand::Play(request) => {
                let SoundRequest { error, path } = request;
                match path.as_deref() {
                    Some(path) => match play_file(path, &rx) {
                        PlayOutcome::Interrupted(request) => Ok(SoundCommand::Play(request)),
                        PlayOutcome::Finished | PlayOutcome::Stopped => {
                            set_playing(false);
                            rx.recv()
                        }
                        PlayOutcome::Failed => {
                            set_playing(false);
                            beep(error);
                            rx.recv()
                        }
                    },
                    None => {
                        set_playing(false);
                        beep(error);
                        rx.recv()
                    }
                }
            }
        };
    }
}

/// Открыть и проиграть файл. Блокирует только фоновый поток звука.
fn play_file(path: &Path, rx: &Receiver<SoundCommand>) -> PlayOutcome {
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
    set_playing(true);
    loop {
        if player.empty() {
            return PlayOutcome::Finished;
        }
        match rx.try_recv() {
            Ok(SoundCommand::Play(request)) => {
                player.stop();
                return PlayOutcome::Interrupted(request);
            }
            Ok(SoundCommand::Stop) => {
                player.stop();
                return PlayOutcome::Stopped;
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

    /// Тесты состояния звука меняют глобальный `PLAYING` — выполняем по одному.
    static STATE_TEST_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn playing_state_is_published_to_subscribers() {
        let _guard = STATE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut rx = subscribe();
        set_playing(true);
        assert!(is_playing());
        assert_eq!(rx.try_recv().ok(), Some(true));
        set_playing(false);
        assert!(!is_playing());
        assert_eq!(rx.try_recv().ok(), Some(false));
        assert_eq!(rx.try_recv().ok(), None);
    }

    #[test]
    fn subscribe_during_playing_gets_current_state() {
        let _guard = STATE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        set_playing(true);
        let mut first = subscribe();
        assert_eq!(
            first.try_recv().ok(),
            Some(true),
            "подписчик во время звука сразу должен узнать, что звук играет"
        );
        let mut second = subscribe();
        assert_eq!(second.try_recv().ok(), Some(true));
        set_playing(false);
        assert_eq!(first.try_recv().ok(), Some(false));
        assert_eq!(second.try_recv().ok(), Some(false));
    }
}
