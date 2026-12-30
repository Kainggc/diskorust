//! Ядро приложения: доменные типы, хранилище (redb), настройки и пути.
//!
//! Крейт не знает ни про сеть, ни про UI, ни про MCP.

pub mod error;
pub mod model;
pub mod paths;
pub mod settings;
pub mod store;

pub use error::{CoreError, CoreResult};
pub use model::*;
pub use paths::{
    MAX_LOCAL_NAME_UNITS, fs_path, local_name_len, path_key, truncate_local_name,
    truncate_local_units, truncate_name_utf16, truncate_utf16, utf16_units,
};
pub use settings::{AppPaths, AppSettings, ByteFormat, ThemePreference};
pub use store::Store;
