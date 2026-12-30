//! Ограничители движка: глобальный лимит одновременных передач файлов
//! (общий для всех задач) и блокировки по локальному пути (чтобы две задачи
//! не писали одновременно один и тот же файл/`.part`).

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};
use tokio::sync::{Mutex as AsyncMutex, Notify};
use tokio_util::sync::CancellationToken;

struct LimiterState {
    limit: usize,
    active: usize,
    next_ticket: u64,
    queue: VecDeque<u64>,
}

/// Глобальный лимит одновременных передач файлов с честной очередью (FIFO).
/// Лимит меняется на лету (`set_limit`): повышенный сразу будит ожидающих,
/// пониженный действует на следующие получения (активные передачи не рвём).
pub(crate) struct TransferLimiter {
    state: Mutex<LimiterState>,
    notify: Notify,
}

/// Разрешение на одну передачу; при сбросе освобождает место и будит очередь.
pub(crate) struct TransferPermit<'a> {
    limiter: &'a TransferLimiter,
}

impl TransferLimiter {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            state: Mutex::new(LimiterState {
                limit: limit.max(1),
                active: 0,
                next_ticket: 0,
                queue: VecDeque::new(),
            }),
            notify: Notify::new(),
        }
    }

    pub(crate) fn set_limit(&self, limit: usize) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.limit = limit.max(1);
        drop(st);
        self.notify.notify_waiters();
    }

    /// Дождаться места (с учётом отмены задачи). `None` — отменили.
    pub(crate) async fn acquire(&self, cancel: &CancellationToken) -> Option<TransferPermit<'_>> {
        let ticket = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.next_ticket = st.next_ticket.wrapping_add(1);
            let t = st.next_ticket;
            st.queue.push_back(t);
            t
        };
        loop {
            if cancel.is_cancelled() {
                self.remove_ticket(ticket);
                return None;
            }
            let notified = self.notify.notified();
            tokio::pin!(notified);
            // Регистрируем ожидание ДО проверки состояния, иначе уведомление
            // об освобождении места можно потерять.
            notified.as_mut().enable();
            {
                let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                if st.queue.front() == Some(&ticket) && st.active < st.limit {
                    st.queue.pop_front();
                    st.active += 1;
                    return Some(TransferPermit { limiter: self });
                }
            }
            tokio::select! {
                _ = cancel.cancelled() => {
                    self.remove_ticket(ticket);
                    return None;
                }
                _ = &mut notified => {}
            }
        }
    }

    fn remove_ticket(&self, ticket: u64) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(pos) = st.queue.iter().position(|t| *t == ticket) {
            st.queue.remove(pos);
        }
        drop(st);
        self.notify.notify_waiters();
    }
}

impl Drop for TransferPermit<'_> {
    fn drop(&mut self) {
        {
            let mut st = self.limiter.state.lock().unwrap_or_else(|e| e.into_inner());
            st.active = st.active.saturating_sub(1);
        }
        self.limiter.notify.notify_waiters();
    }
}

/// Глобальный ограничитель скорости (token bucket) для всех передач.
/// `rate = 0` — без ограничения. Скорость меняется на лету.
pub(crate) struct SpeedLimiter {
    state: Mutex<SpeedState>,
}

struct SpeedState {
    rate_bps: u64,
    tokens: f64,
    last: std::time::Instant,
}

impl SpeedLimiter {
    pub(crate) fn new(kbps: u32) -> Self {
        Self {
            state: Mutex::new(SpeedState {
                rate_bps: kbps as u64 * 1000 / 8,
                tokens: 0.0,
                last: std::time::Instant::now(),
            }),
        }
    }

    pub(crate) fn set_kbps(&self, kbps: u32) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.rate_bps = kbps as u64 * 1000 / 8;
        st.tokens = 0.0;
        st.last = std::time::Instant::now();
    }

    /// Пропустить `bytes` байт через общий лимит. `false` — отмена.
    pub(crate) async fn throttle(&self, mut bytes: u64, cancel: &CancellationToken) -> bool {
        while bytes > 0 {
            if cancel.is_cancelled() {
                return false;
            }
            let rate = {
                let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                st.rate_bps
            };
            if rate == 0 {
                return true;
            }
            let part = bytes.min(rate.max(1));
            loop {
                if cancel.is_cancelled() {
                    return false;
                }
                let wait = {
                    let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                    let now = std::time::Instant::now();
                    let elapsed = now.duration_since(st.last).as_secs_f64();
                    st.last = now;
                    let cap = rate as f64;
                    st.tokens = (st.tokens + elapsed * rate as f64).min(cap);
                    if st.tokens >= part as f64 {
                        st.tokens -= part as f64;
                        0.0
                    } else {
                        ((part as f64 - st.tokens) / rate as f64).min(0.2)
                    }
                };
                if wait <= 0.0 {
                    break;
                }
                tokio::select! {
                    _ = cancel.cancelled() => return false,
                    _ = tokio::time::sleep(std::time::Duration::from_secs_f64(wait)) => {}
                }
            }
            bytes -= part;
        }
        true
    }
}

/// Блокировки по локальному пути: одна асинхронная блокировка на
/// нормализованный путь (в Windows — без учёта регистра). В таблице хранятся
/// слабые ссылки, поэтому память не растёт на миллионах файлов.
pub(crate) struct PathLocks {
    inner: Mutex<HashMap<String, Weak<AsyncMutex<()>>>>,
}

impl PathLocks {
    pub(crate) fn new() -> Self {
        Self {
            inner: Mutex::new(HashMap::new()),
        }
    }

    pub(crate) fn lock_for(&self, path: &Path) -> Arc<AsyncMutex<()>> {
        let key = normalize_key(path);
        let mut map = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = map.get(&key)
            && let Some(existing) = entry.upgrade()
        {
            return existing;
        }
        if map.len() >= 1024 {
            map.retain(|_, w| w.strong_count() > 0);
        }
        let lock = Arc::new(AsyncMutex::new(()));
        map.insert(key, Arc::downgrade(&lock));
        lock
    }
}

/// Ключ пути для блокировки: абсолютный путь; на Windows и macOS — нижний
/// регистр (две задачи могут указать одну папку в разном регистре).
fn normalize_key(path: &Path) -> String {
    let abs: PathBuf = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    if cfg!(windows) {
        abs.to_string_lossy().replace('/', "\\").to_lowercase()
    } else if cfg!(target_os = "macos") {
        abs.to_string_lossy().to_lowercase()
    } else {
        abs.to_string_lossy().into_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[tokio::test]
    async fn speed_limiter_throttles_and_cancels() {
        let cancel = CancellationToken::new();
        let limiter = SpeedLimiter::new(512); // 512 Кбит/с = 64 КБ/с
        let started = Instant::now();
        assert!(limiter.throttle(16 * 1024, &cancel).await);
        let elapsed = started.elapsed();
        assert!(
            elapsed >= std::time::Duration::from_millis(150),
            "16 КБ при 512 Кбит/с должны ждать ~250 мс, прошло {elapsed:?}"
        );
        cancel.cancel();
        assert!(!limiter.throttle(1024, &cancel).await);
        // 0 — без ограничения (проверка не ждёт токенов)
        let limiter = SpeedLimiter::new(0);
        assert!(
            limiter
                .throttle(10_000_000, &CancellationToken::new())
                .await
        );
    }
}
