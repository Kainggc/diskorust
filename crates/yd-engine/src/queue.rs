//! Явная очередь активных задач: не больше `limit` задач одновременно,
//! остальные ждут в порядке `waiting` (с возможностью переставить).
//!
//! Раньше лимит держал `tokio::sync::Semaphore`, но он не даёт позиции в
//! очереди и управления порядком. Здесь очередь хранится явно; задача
//! получает слот, когда её запись в `active`, и освобождает его через
//! `TaskSlot` (по уникальному токену — быстрый пауза→продолжить не путает
//! старый и новый запуск одной задачи).

use crate::events::EngineEvent;
use std::collections::{HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use tokio::sync::{Notify, broadcast};
use tokio_util::sync::CancellationToken;

/// Публичный снимок очереди для UI/API/CLI.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QueueSnapshot {
    /// Максимум одновременно активных задач.
    pub limit: usize,
    /// Активные задачи в порядке получения слота (старые → новые).
    pub active: Vec<String>,
    /// Ожидающие задачи в порядке запуска (первая — следующая).
    pub waiting: Vec<String>,
}

#[derive(Clone)]
struct QueueEntry {
    token: u64,
    task_id: String,
}

struct QueueState {
    limit: usize,
    active: Vec<QueueEntry>,
    waiting: VecDeque<QueueEntry>,
    next_token: u64,
}

pub(crate) struct TaskQueue {
    state: Mutex<QueueState>,
    notify: Notify,
}

/// Билет очереди: задача уже зарегистрирована в `waiting`/`active`, но слот
/// ещё не обязательно получен. Позволяет до `wait()` выполнять обход ссылки
/// (чтобы у задачи в очереди сразу появились название, размер и файлы), а при
/// ошибке/отмене до слота убрать задачу из очереди через `Drop`.
pub(crate) struct TaskReservation {
    queue: Arc<TaskQueue>,
    events: broadcast::Sender<EngineEvent>,
    token: u64,
    task_id: String,
    finished: bool,
}

/// Пропуск активной задачи: при сбросе освобождает место и будит очередь.
pub(crate) struct TaskSlot {
    queue: Arc<TaskQueue>,
    events: broadcast::Sender<EngineEvent>,
    token: u64,
    task_id: String,
}

impl TaskQueue {
    pub(crate) fn new(limit: usize) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(QueueState {
                limit: limit.max(1),
                active: Vec::new(),
                waiting: VecDeque::new(),
                next_token: 0,
            }),
            notify: Notify::new(),
        })
    }

    pub(crate) fn snapshot(&self) -> QueueSnapshot {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        QueueSnapshot {
            limit: st.limit,
            active: st.active.iter().map(|e| e.task_id.clone()).collect(),
            waiting: st.waiting.iter().map(|e| e.task_id.clone()).collect(),
        }
    }

    pub(crate) fn limit(&self) -> usize {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).limit
    }

    /// Позиция в очереди ожидания (1 — следующая на запуск).
    pub(crate) fn position(&self, task_id: &str) -> Option<usize> {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.waiting
            .iter()
            .position(|e| e.task_id == task_id)
            .map(|p| p + 1)
    }

    /// Изменить лимит активных задач; вернуть id задач, получивших слот.
    pub(crate) fn set_limit(&self, limit: usize) -> Vec<String> {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.limit = limit.max(1);
        let started = Self::pump_locked(&mut st);
        let mut changed: Vec<String> = started.into_iter().map(|e| e.task_id).collect();
        changed.extend(st.waiting.iter().map(|e| e.task_id.clone()));
        drop(st);
        self.notify.notify_waiters();
        changed
    }

    /// Выдать свободные слоты первым задачам очереди; вернуть id стартовавших.
    pub(crate) fn pump(&self) -> Vec<String> {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let started = Self::pump_locked(&mut st);
        let changed: Vec<String> = started.into_iter().map(|e| e.task_id).collect();
        drop(st);
        if !changed.is_empty() {
            self.notify.notify_waiters();
        }
        changed
    }

    /// Перенести ожидающую задачу в начало очереди. `true` — порядок изменился.
    pub(crate) fn promote(&self, task_id: &str) -> bool {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let Some(pos) = st.waiting.iter().position(|e| e.task_id == task_id) else {
            return false;
        };
        if pos == 0 {
            return false;
        }
        if let Some(e) = st.waiting.remove(pos) {
            st.waiting.push_front(e);
        }
        true
    }

    fn pump_locked(st: &mut QueueState) -> Vec<QueueEntry> {
        let mut started = Vec::new();
        while st.active.len() < st.limit {
            let Some(entry) = st.waiting.pop_front() else {
                break;
            };
            st.active.push(entry.clone());
            started.push(entry);
        }
        started
    }

    /// Освободить слот по токену; вернуть id изменившихся задач для событий.
    fn release(&self, token: u64, task_id: &str) -> Vec<String> {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let mut changed = Vec::new();
        if let Some(pos) = st.active.iter().position(|e| e.token == token) {
            st.active.remove(pos);
            changed.push(task_id.to_string());
        }
        let started = Self::pump_locked(&mut st);
        changed.extend(started.into_iter().map(|e| e.task_id));
        changed.extend(st.waiting.iter().map(|e| e.task_id.clone()));
        drop(st);
        if !changed.is_empty() {
            self.notify.notify_waiters();
        }
        changed
    }

    /// Зарегистрировать задачу в очереди и сразу вернуть билет: если есть
    /// свободный слот, задача уже в `active`, иначе — в `waiting`. Позволяет
    /// выполнять обход до `wait()` и при этом занимать своё место в очереди.
    pub(crate) fn reserve(
        self: &Arc<Self>,
        task_id: &str,
        cancel: &CancellationToken,
        events: broadcast::Sender<EngineEvent>,
    ) -> Option<TaskReservation> {
        if cancel.is_cancelled() {
            return None;
        }
        let token = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.next_token = st.next_token.wrapping_add(1);
            let token = st.next_token;
            st.waiting.push_back(QueueEntry {
                token,
                task_id: task_id.to_string(),
            });
            let started = Self::pump_locked(&mut st);
            let active = st.active.iter().any(|e| e.token == token);
            drop(st);
            self.notify.notify_waiters();
            if !active {
                let mut changed: Vec<String> = started.into_iter().map(|e| e.task_id).collect();
                changed.push(task_id.to_string());
                emit_changed(&events, &changed);
            }
            token
        };
        Some(TaskReservation {
            queue: self.clone(),
            events,
            token,
            task_id: task_id.to_string(),
            finished: false,
        })
    }

    /// Дождаться слота активной задачи. `None` — задача отменена/поставлена
    /// на паузу/удалена до получения слота.
    pub(crate) async fn acquire(
        self: &Arc<Self>,
        task_id: &str,
        cancel: &CancellationToken,
        events: broadcast::Sender<EngineEvent>,
    ) -> Option<TaskSlot> {
        self.reserve(task_id, cancel, events)?.wait(cancel).await
    }

    fn cancel_waiting(&self, token: u64, task_id: &str) -> Vec<String> {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let mut changed = Vec::new();
        // Задачу могли успеть поднять из waiting в active прямо перед
        // отменой — тогда слот тоже надо вернуть в очередь.
        if let Some(pos) = st.active.iter().position(|e| e.token == token) {
            st.active.remove(pos);
            changed.push(task_id.to_string());
            let started = Self::pump_locked(&mut st);
            changed.extend(started.into_iter().map(|e| e.task_id));
        }
        st.waiting.retain(|e| e.token != token);
        changed.extend(st.waiting.iter().map(|e| e.task_id.clone()));
        if changed.is_empty() {
            changed.push(task_id.to_string());
        }
        drop(st);
        self.notify.notify_waiters();
        changed
    }

    fn release_locked(st: &mut QueueState, token: u64, task_id: &str) -> Vec<String> {
        let mut changed = Vec::new();
        if let Some(pos) = st.active.iter().position(|e| e.token == token) {
            st.active.remove(pos);
            changed.push(task_id.to_string());
        }
        let started = Self::pump_locked(st);
        changed.extend(started.into_iter().map(|e| e.task_id));
        changed.extend(st.waiting.iter().map(|e| e.task_id.clone()));
        changed
    }
}

impl TaskReservation {
    /// Задача уже получила слот (или была перемещена в активные), пока шёл
    /// обход/подготовка.
    pub(crate) fn is_active(&self) -> bool {
        let st = self.queue.state.lock().unwrap_or_else(|e| e.into_inner());
        st.active.iter().any(|e| e.token == self.token)
    }

    /// Дождаться, пока задача получит слот активной (или отменится).
    /// `true` — задача стала активной; `false` — отмена до получения слота.
    /// Используется, чтобы перевести статус в `Scanning`, если слот дали
    /// посреди обхода ссылки.
    pub(crate) async fn wait_active(&self, cancel: &CancellationToken) -> bool {
        loop {
            if cancel.is_cancelled() {
                return false;
            }
            let notified = self.queue.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            {
                let st = self.queue.state.lock().unwrap_or_else(|e| e.into_inner());
                if st.active.iter().any(|e| e.token == self.token) {
                    return true;
                }
            }
            tokio::select! {
                _ = cancel.cancelled() => return false,
                _ = &mut notified => {}
            }
        }
    }

    /// Дождаться слота активной задачи. `None` — задача отменена/поставлена
    /// на паузу/удалена до получения слота.
    pub(crate) async fn wait(mut self, cancel: &CancellationToken) -> Option<TaskSlot> {
        if cancel.is_cancelled() {
            let changed = self.queue.cancel_waiting(self.token, &self.task_id);
            emit_changed(&self.events, &changed);
            self.finished = true;
            return None;
        }
        loop {
            if cancel.is_cancelled() {
                let changed = self.queue.cancel_waiting(self.token, &self.task_id);
                emit_changed(&self.events, &changed);
                self.finished = true;
                return None;
            }
            // Регистрируем ожидание ДО проверки состояния, чтобы не потерять
            // уведомление об освобождении слота.
            let notified = self.queue.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            {
                let mut st = self.queue.state.lock().unwrap_or_else(|e| e.into_inner());
                if st.active.iter().any(|e| e.token == self.token) {
                    if cancel.is_cancelled() {
                        let changed = TaskQueue::release_locked(&mut st, self.token, &self.task_id);
                        drop(st);
                        emit_changed(&self.events, &changed);
                        self.queue.notify.notify_waiters();
                        self.finished = true;
                        return None;
                    }
                    self.finished = true;
                    return Some(TaskSlot {
                        queue: self.queue.clone(),
                        events: self.events.clone(),
                        token: self.token,
                        task_id: self.task_id.clone(),
                    });
                }
            }
            tokio::select! {
                _ = cancel.cancelled() => {
                    let changed = self.queue.cancel_waiting(self.token, &self.task_id);
                    emit_changed(&self.events, &changed);
                    self.finished = true;
                    return None;
                }
                _ = &mut notified => {}
            }
        }
    }
}

impl Drop for TaskReservation {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        let changed = self.queue.cancel_waiting(self.token, &self.task_id);
        emit_changed(&self.events, &changed);
    }
}

impl Drop for TaskSlot {
    fn drop(&mut self) {
        let changed = self.queue.release(self.token, &self.task_id);
        emit_changed(&self.events, &changed);
    }
}

fn emit_changed(events: &broadcast::Sender<EngineEvent>, ids: &[String]) {
    let mut seen = HashSet::new();
    for id in ids {
        if seen.insert(id.as_str()) {
            let _ = events.send(EngineEvent::TaskChanged {
                task_id: id.clone(),
            });
        }
    }
}
