//! Слой приложения: AppService (владелец store + движка), контрольный HTTP API
//! на loopback (127.0.0.1) с Bearer-токеном и клиент к нему.
//!
//! GUI-процесс — единственный владелец состояния. `yd-mcp` и `yd-cli` работают
//! только через `ControlClient`.

pub mod account;
pub mod client;
pub mod control;
pub mod dto;
pub mod error;
pub mod file_acl;
pub mod server;
pub mod service;

pub use client::ControlClient;
pub use control::{API_VERSION, ControlInfo};
pub use dto::*;
pub use error::ControlError;
pub use server::ControlServer;
pub use service::AppService;
