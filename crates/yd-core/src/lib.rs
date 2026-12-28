//! Ядро приложения: доменные типы, хранилище (redb), настройки и пути.
//!
//! Крейт не знает ни про сеть, ни про UI, ни про MCP.

pub mod error;
pub mod model;
pub mod settings;
pub mod store;

pub use error::{CoreError, CoreResult};
pub use model::*;
pub use settings::{AppPaths, AppSettings, ByteFormat};
pub use store::Store;
