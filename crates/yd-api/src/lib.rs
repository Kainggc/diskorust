//! Клиент REST API Яндекс.Диска.
//!
//! - публичные ресурсы (без токена): метаданные, список файлов, ссылка на скачивание;
//! - свой диск (OAuth): инфо о диске, листинг, ссылки на скачивание/загрузку, создание папок;
//! - OAuth device flow (заготовка `oauth`).
//!
//! Все URL API настраиваются через `DiskClient::with_base` — для тестов с wiremock.

pub mod client;
pub mod error;
pub mod google;
pub mod link;
pub mod mailru;
pub mod models;
pub mod netcheck;
pub mod oauth;
pub mod update;

pub use client::{DEFAULT_API_BASE, DiskClient};
pub use error::{ApiError, ApiResult};
pub use google::{
    DEFAULT_GOOGLE_BASE, GOOGLE_FOLDER_MIME, GOOGLE_NATIVE_PREFIX, GOOGLE_SHORTCUT_MIME,
    GoogleDriveClient, GoogleFile, GooglePage, GoogleShortcutDetails,
};
pub use link::{PublicSource, detect_public_link, extract_public_key};
pub use mailru::{
    DEFAULT_MAILRU_BASE, MailRuClient, MailRuMeta, MailRuPage, encode_path, encode_weblink,
};
pub use models::{DiskInfo, Link, PublicMeta, ResourceList, User};
pub use netcheck::ConnectionInfo;
pub use oauth::{DeviceCode, OAuthApp, OAuthClient, OAuthToken, TokenPoll};
pub use update::{
    GITHUB_API_BASE, GITHUB_REPO, ReleaseInfo, UpdateClient, is_newer, normalize_version,
    parse_version,
};
