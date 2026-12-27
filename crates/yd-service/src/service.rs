//! `AppService` — фасад приложения. Владелец: GUI-процесс (`yd-app`).
//!
//! Создаёт `Store`, `Engine` (на tokio-runtime) и контрольный HTTP-сервер на
//! loopback. Все мутации идут через команды; GUI читает снимки и слушает
//! события. Реализация сервера — этап 6.

use std::sync::Arc;
use yd_core::{AppPaths, CoreResult, Store, TaskId};

/// Фасад приложения (заготовка контракта; реализация — этап 6).
pub struct AppService {
    paths: AppPaths,
    store: Arc<Store>,
}

impl AppService {
    /// Открыть хранилище и подготовить сервис (движок и HTTP-сервер — этап 6).
    pub fn new(paths: AppPaths) -> CoreResult<Self> {
        paths.ensure_dirs()?;
        let store = Store::open(paths.db_path())?;
        Ok(Self {
            paths,
            store: Arc::new(store),
        })
    }

    pub fn paths(&self) -> &AppPaths {
        &self.paths
    }

    pub fn store(&self) -> &Arc<Store> {
        &self.store
    }

    pub fn create_download(&self, _url: &str, _dest_dir: std::path::PathBuf) -> CoreResult<TaskId> {
        todo!("yd-service: создание задачи загрузки — этап 6")
    }
}
