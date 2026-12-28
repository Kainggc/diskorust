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
            let mut st = self
                .limiter
                .state
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            st.active = st.active.saturating_sub(1);
        }
        self.limiter.notify.notify_waiters();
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
        if let Some(entry) = map.get(&key) {
            if let Some(existing) = entry.upgrade() {
                return existing;
            }
        }
        if map.len() >= 1024 {
            map.retain(|_, w| w.strong_count() > 0);
        }
        let lock = Arc::new(AsyncMutex::new(()));
        map.insert(key, Arc::downgrade(&lock));
        lock
    }
}

/// Ключ пути для блокировки: абсолютный путь, прямые слэши и (в Windows)
/// нижний регистр — две задачи могут указать одну папку по-разному.
fn normalize_key(path: &Path) -> String {
    let abs: PathBuf = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let s = abs.to_string_lossy().replace('/', "\\");
    if cfg!(windows) {
        s.to_lowercase()
    } else {
        s
    }
}
