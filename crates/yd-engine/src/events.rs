use yd_core::{FileStatus, TaskId, TaskStatus};

/// События движка. GUI/MCP-мост подписываются через `broadcast`.
#[derive(Clone, Debug)]
pub enum EngineEvent {
    /// Статус задачи или список файлов изменился (надо перечитать снимок).
    TaskChanged { task_id: TaskId },
    /// Агрегированный прогресс (не чаще ~10 раз/с).
    Progress {
        task_id: TaskId,
        status: TaskStatus,
        done_files: u64,
        total_files: u64,
        done_bytes: u64,
        total_bytes: u64,
        bytes_per_sec: u64,
    },
    /// Файл перешёл в новое состояние.
    FileChanged {
        task_id: TaskId,
        idx: u32,
        status: FileStatus,
        bytes_done: u64,
    },
    /// Задача завершилась.
    Finished { task_id: TaskId, status: TaskStatus },
    /// Служебное сообщение для лога.
    Log { message: String },
}
