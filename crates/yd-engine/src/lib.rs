//! Движок загрузок и выгрузки.
//!
//! Отвечает за: очередь задач, пул воркеров (по умолчанию 16), докачку через
//! HTTP Range и `.part`, проверку хэшей (SHA-256 → MD5), рекурсивный обход
//! публичных папок, паузу/возобновление/отмену, режим verify-only и выгрузку
//! файлов на свой Диск.
//!
//! Не зависит от UI и MCP: общается событиями (`events`) и командами (`engine`).

pub mod download;
pub mod engine;
pub mod events;
pub mod upload;
pub mod verify;

pub use engine::{Command, Engine, EngineConfig};
pub use events::EngineEvent;
pub use verify::{hash_file, part_path, verify_entry};
