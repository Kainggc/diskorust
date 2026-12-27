//! Движок: конфигурация, команды и точки входа.
//!
//! Реализация очереди/воркеров — этапы 3–4. Здесь зафиксирован публичный
//! контракт, чтобы `yd-service` и `yd-app` писались против него сразу.

use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::broadcast;
use yd_core::{AppSettings, CoreResult, Store, TaskId};

use crate::events::EngineEvent;

/// Размер канала событий (при переполнении подписчик получает `Lagged`).
pub const EVENT_CHANNEL_CAPACITY: usize = 1024;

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
        }
    }
}

impl From<&AppSettings> for EngineConfig {
    fn from(s: &AppSettings) -> Self {
        Self {
            concurrency: s.concurrency.max(1),
            verify_after_download: s.verify_after_download,
            keep_part_on_cancel: s.keep_part_on_cancel,
            ..Self::default()
        }
    }
}

/// Команды движку (от GUI, контрольного API, MCP).
#[derive(Clone, Debug)]
pub enum Command {
    /// Начать/поставить в очередь скачивание по публичной ссылке.
    StartDownload { task_id: TaskId },
    /// Выгрузить локальные пути на Диск (задача уже создана в Store).
    StartUpload { task_id: TaskId },
    /// Пауза: отменить in-flight запросы, сохранить `.part` и прогресс.
    Pause(TaskId),
    /// Продолжить с паузой/после перезапуска.
    Resume(TaskId),
    /// Отмена задачи.
    Cancel(TaskId),
    /// Запустить verify-only для задачи загрузки.
    VerifyOnly(TaskId),
    /// Удалить задачу из Store (файлы на диске не трогаем).
    Remove(TaskId),
}

/// Движок загрузок/выгрузки.
///
/// Создаётся один раз владельцем процесса (GUI). Клонируется через `Arc<Engine>`.
pub struct Engine {
    config: EngineConfig,
    store: Arc<Mutex<Store>>,
    events: broadcast::Sender<EngineEvent>,
    api: yd_api::DiskClient,
}

impl Engine {
    pub fn new(store: Arc<Mutex<Store>>, api: yd_api::DiskClient, config: EngineConfig) -> Self {
        let (events, _) = broadcast::channel(EVENT_CHANNEL_CAPACITY);
        Self {
            config,
            store,
            events,
            api,
        }
    }

    pub fn config(&self) -> &EngineConfig {
        &self.config
    }

    pub fn api(&self) -> &yd_api::DiskClient {
        &self.api
    }

    pub fn store(&self) -> &Arc<Mutex<Store>> {
        &self.store
    }

    /// Подписка на события (для GUI/моста).
    pub fn subscribe(&self) -> broadcast::Receiver<EngineEvent> {
        self.events.subscribe()
    }

    pub fn emit(&self, event: EngineEvent) {
        let _ = self.events.send(event);
    }

    /// Обработка команды. Реализация — этапы 3–4.
    pub async fn handle(&self, _cmd: Command) -> CoreResult<()> {
        todo!("yd-engine: очередь и воркеры реализуются на этапах 3–4")
    }

    /// При старте приложения: задачи, оставшиеся в Running/Scanning/Verifying,
    /// переводятся в Paused (их можно продолжить, `.part` сохраняются).
    pub fn recover_on_startup(&self) -> CoreResult<usize> {
        todo!("yd-engine: восстановление задач после перезапуска — этап 5")
    }
}
