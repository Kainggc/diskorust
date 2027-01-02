//! Движок загрузок и выгрузки.
//!
//! Отвечает за: обход публичной ссылки, очередь задач, пул воркеров
//! (по умолчанию 16), докачку через HTTP Range и `.part`, инкрементальную
//! проверку хэшей (SHA-256 → MD5), паузу/возобновление/отмену, verify-only и
//! (в перспективе) выгрузку на свой Диск.
//!
//! Не зависит от UI и MCP: общается событиями (`events`) и командами (`engine`).

pub mod download;
pub mod engine;
pub mod events;
mod limits;
mod queue;
pub mod upload;
pub mod verify;

pub use download::{DownloadRequest, RemoteFile, sanitize_name};
pub use engine::{
    Command, Engine, EngineConfig, FileSlot, MAX_CONCURRENT_SCANS, RescanOutcome, TaskRuntime,
};
pub use events::EngineEvent;
pub use queue::QueueSnapshot;
pub use verify::{Hasher, hash_file, part_path, verify_entry};
