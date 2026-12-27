//! DTO контрольного API (общие для сервера и клиента).

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use yd_core::{Task, TaskId};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CreateDownloadRequest {
    /// Публичная ссылка Яндекс.Диска (или сам public_key).
    pub url: String,
    pub dest_dir: PathBuf,
    /// Сколько файлов одновременно; `None` — глобальная настройка.
    #[serde(default)]
    pub concurrency: Option<usize>,
    /// Проверять хэши после скачивания; `None` — глобальная настройка.
    #[serde(default)]
    pub verify: Option<bool>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CreateUploadRequest {
    pub paths: Vec<PathBuf>,
    /// Папка на Диске (например `/backups`).
    pub dest_dir: String,
    #[serde(default)]
    pub overwrite: Option<bool>,
    #[serde(default)]
    pub concurrency: Option<usize>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TaskAccepted {
    pub task_id: TaskId,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StatusResponse {
    pub app_version: String,
    pub api_version: u32,
    pub pid: u32,
    pub concurrency: usize,
    pub active_tasks: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TaskDetail {
    pub task: Task,
    pub files: Vec<yd_core::FileEntry>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ErrorEnvelope {
    pub error: ErrorDetail,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ErrorDetail {
    pub code: String,
    pub message: String,
}

impl ErrorEnvelope {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            error: ErrorDetail {
                code: code.into(),
                message: message.into(),
            },
        }
    }
}
