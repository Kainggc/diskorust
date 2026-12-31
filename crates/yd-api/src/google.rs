//! Клиент Google Drive API v3 для публичных ссылок (файлы и папки,
//! открытые «всем, у кого есть ссылка»). Работает по API-ключу пользователя,
//! передаваемому в заголовке `X-Goog-Api-Key` (в URL ключ не попадает).
//!
//! Документы Google (Docs/Таблицы/Презентации) и ярлыки не скачиваются:
//! `alt=media` для них недоступен, поэтому обход пропускает их.

use crate::error::{ApiError, ApiResult};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, RwLock};
use std::time::Duration;

/// Базовый адрес Google API (путь Drive API — `/drive/v3/...`).
pub const DEFAULT_GOOGLE_BASE: &str = "https://www.googleapis.com";
/// MIME-тип папки Google Диска.
pub const GOOGLE_FOLDER_MIME: &str = "application/vnd.google-apps.folder";
/// MIME-тип ярлыка Google Диска.
pub const GOOGLE_SHORTCUT_MIME: &str = "application/vnd.google-apps.shortcut";
/// Префикс «родных» документов Google (Docs, Таблицы, Презентации и т.п.).
pub const GOOGLE_NATIVE_PREFIX: &str = "application/vnd.google-apps.";

/// Клиент Google Drive API v3. Клонируется дёшево; API-ключ общий для клонов
/// (как токен `DiskClient`) и обновляется через `set_key` без пересоздания.
#[derive(Clone)]
pub struct GoogleDriveClient {
    http: reqwest::Client,
    base: String,
    key: Arc<RwLock<Option<String>>>,
}

impl Default for GoogleDriveClient {
    fn default() -> Self {
        Self::new()
    }
}

impl GoogleDriveClient {
    pub fn new() -> Self {
        Self::with_base(DEFAULT_GOOGLE_BASE)
    }

    /// Клиент с произвольным базовым адресом (для тестов/моков).
    pub fn with_base(base: impl Into<String>) -> Self {
        let http = reqwest::Client::builder()
            .user_agent(concat!("Diskorust/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(crate::client::DEFAULT_READ_TIMEOUT)
            .pool_max_idle_per_host(64)
            .pool_idle_timeout(Duration::from_secs(90))
            .build()
            .expect("не удалось создать HTTP-клиент Google Диска");
        Self {
            http,
            base: base.into().trim_end_matches('/').to_string(),
            key: Arc::new(RwLock::new(None)),
        }
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    /// Задать API-ключ (`None` или пустая строка — очистить).
    pub fn set_key(&self, key: Option<String>) {
        let next = key.map(|k| k.trim().to_string()).filter(|k| !k.is_empty());
        *self.key.write().unwrap_or_else(|e| e.into_inner()) = next;
    }

    pub fn has_key(&self) -> bool {
        self.key
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .as_deref()
            .is_some_and(|k| !k.trim().is_empty())
    }

    fn key(&self) -> ApiResult<String> {
        self.key
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .filter(|k| !k.trim().is_empty())
            .ok_or_else(|| ApiError::Google {
                status: 0,
                reason: "no_key".into(),
                message: "не задан Google API-ключ (Настройки → Подключение → Google Диск)".into(),
                retry_after: None,
            })
    }

    fn api_url(&self, path: &str) -> String {
        format!("{}{}", self.base, path)
    }

    async fn get_json<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, String)],
    ) -> ApiResult<T> {
        let key = self.key()?;
        let resp = self
            .http
            .get(self.api_url(path))
            .header("X-Goog-Api-Key", key)
            .query(query)
            .timeout(Duration::from_secs(30))
            .send()
            .await?;
        let http_status = resp.status();
        let retry_after = parse_retry_after(resp.headers());
        let bytes = resp.bytes().await?;
        if http_status.is_success() {
            serde_json::from_slice(&bytes).map_err(|e| {
                ApiError::Decode(format!(
                    "ответ Google Диска не разобран ({} байт): {e}",
                    bytes.len()
                ))
            })
        } else {
            Err(api_error_from_body(
                http_status.as_u16(),
                retry_after,
                &bytes,
            ))
        }
    }

    /// Метаданные файла или папки по Google ID.
    pub async fn meta(&self, file_id: &str) -> ApiResult<GoogleFile> {
        let path = format!("/drive/v3/files/{}", encode_id(file_id));
        let query = vec![
            (
                "fields",
                "id,name,mimeType,size,md5Checksum,trashed,shortcutDetails".to_string(),
            ),
            ("supportsAllDrives", "true".to_string()),
        ];
        self.get_json(&path, &query).await
    }

    /// Страница листинга папки (дети папки, не в корзине). Для общих дисков
    /// включены `supportsAllDrives` и `includeItemsFromAllDrives`.
    pub async fn list_folder(
        &self,
        folder_id: &str,
        page_token: Option<&str>,
        page_size: u32,
    ) -> ApiResult<GooglePage> {
        let id = folder_id.replace('\\', "\\\\").replace('\'', "\\'");
        let mut query = vec![
            ("q", format!("'{id}' in parents and trashed = false")),
            (
                "fields",
                "nextPageToken,files(id,name,mimeType,size,md5Checksum,shortcutDetails)"
                    .to_string(),
            ),
            ("pageSize", page_size.clamp(1, 1000).to_string()),
            ("supportsAllDrives", "true".to_string()),
            ("includeItemsFromAllDrives", "true".to_string()),
        ];
        if let Some(t) = page_token
            && !t.is_empty()
        {
            query.push(("pageToken", t.to_string()));
        }
        self.get_json("/drive/v3/files", &query).await
    }

    /// Начать скачивание файла через `files.get?alt=media` с поддержкой
    /// `Range: bytes=<offset>-`. Ответы 200/206/416 возвращаются как есть
    /// (их обрабатывает движок), остальные превращаются в понятную ошибку.
    pub async fn download_start(&self, file_id: &str, offset: u64) -> ApiResult<reqwest::Response> {
        let key = self.key()?;
        let mut rb = self
            .http
            .get(self.api_url(&format!("/drive/v3/files/{}", encode_id(file_id))))
            .header("X-Goog-Api-Key", key)
            .query(&[
                ("alt", "media".to_string()),
                ("supportsAllDrives", "true".to_string()),
            ]);
        if offset > 0 {
            rb = rb.header(reqwest::header::RANGE, format!("bytes={offset}-"));
        }
        let resp = rb.send().await?;
        let status = resp.status().as_u16();
        if status == 200 || status == 206 || status == 416 {
            return Ok(resp);
        }
        let retry_after = parse_retry_after(resp.headers());
        let bytes = resp.bytes().await.unwrap_or_default();
        Err(api_error_from_body(status, retry_after, &bytes))
    }
}

/// Файл/папка Google Диска из ответа API.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoogleFile {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub mime_type: String,
    /// Размер приходит строкой; для папок и документов Google отсутствует.
    #[serde(default)]
    pub size: Option<String>,
    #[serde(default)]
    pub md5_checksum: Option<String>,
    #[serde(default)]
    pub trashed: Option<bool>,
    #[serde(default)]
    pub shortcut_details: Option<GoogleShortcutDetails>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoogleShortcutDetails {
    #[serde(default)]
    pub target_id: Option<String>,
    #[serde(default)]
    pub target_mime_type: Option<String>,
}

/// Страница листинга папки.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GooglePage {
    #[serde(default)]
    pub next_page_token: Option<String>,
    #[serde(default)]
    pub files: Vec<GoogleFile>,
}

impl GoogleFile {
    pub fn is_folder(&self) -> bool {
        self.mime_type == GOOGLE_FOLDER_MIME
    }

    pub fn is_shortcut(&self) -> bool {
        self.mime_type == GOOGLE_SHORTCUT_MIME
    }

    /// «Родной» документ Google (Docs/Таблицы/Презентации/…): `alt=media`
    /// для него не работает, из папки пропускается.
    pub fn is_native_google_doc(&self) -> bool {
        self.mime_type.starts_with(GOOGLE_NATIVE_PREFIX) && !self.is_folder() && !self.is_shortcut()
    }

    pub fn size_bytes(&self) -> u64 {
        self.size
            .as_deref()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .unwrap_or(0)
    }

    pub fn display_name(&self) -> &str {
        let n = self.name.trim();
        if n.is_empty() { "unnamed" } else { n }
    }
}

fn encode_id(id: &str) -> String {
    // Google ID — только [A-Za-z0-9_-]; всё остальное на всякий случай
    // кодируем, чтобы не собрать лишний сегмент пути.
    let mut out = String::with_capacity(id.len());
    for b in id.bytes() {
        if b.is_ascii_alphanumeric() || b == b'-' || b == b'_' {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn parse_retry_after(headers: &reqwest::header::HeaderMap) -> Option<u64> {
    headers
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
}

#[derive(Deserialize)]
struct GoogleErrorEnvelope {
    #[serde(default)]
    error: GoogleErrorBody,
}

#[derive(Default, Deserialize)]
struct GoogleErrorBody {
    #[serde(default)]
    message: String,
    #[serde(default)]
    status: String,
    #[serde(default)]
    errors: Vec<GoogleErrorItem>,
}

#[derive(Default, Deserialize)]
struct GoogleErrorItem {
    #[serde(default)]
    reason: String,
}

fn api_error_from_body(status: u16, retry_after: Option<u64>, bytes: &[u8]) -> ApiError {
    let parsed: Option<GoogleErrorEnvelope> = serde_json::from_slice(bytes).ok();
    let (raw_message, reason) = match parsed {
        Some(env) => {
            let reason = env
                .error
                .errors
                .iter()
                .find(|e| !e.reason.trim().is_empty())
                .map(|e| e.reason.clone())
                .filter(|r| !r.trim().is_empty())
                .unwrap_or_else(|| {
                    if env.error.status.trim().is_empty() {
                        "error".to_string()
                    } else {
                        env.error.status.to_ascii_lowercase()
                    }
                });
            (env.error.message, reason)
        }
        None => {
            let snippet = String::from_utf8_lossy(&bytes[..bytes.len().min(240)]).into_owned();
            (snippet, "http_error".to_string())
        }
    };
    let message = friendly_message(status, &reason, &raw_message);
    ApiError::Google {
        status,
        reason,
        message,
        retry_after,
    }
}

fn friendly_message(status: u16, reason: &str, raw: &str) -> String {
    let r = reason.to_ascii_lowercase();
    let raw_l = raw.to_ascii_lowercase();
    if raw_l.contains("api key")
        || r == "keyinvalid"
        || (status == 400 && r == "badrequest" && raw_l.contains("key"))
    {
        return "API-ключ Google не принят: проверьте ключ и что Google Drive API включён в проекте"
            .to_string();
    }
    if status == 401 {
        return "Google API-ключ не принят или недействителен".to_string();
    }
    if r == "downloadquotaexceeded" {
        return "Google временно ограничил скачивание этого файла (квота Google). Попробуйте позже"
            .to_string();
    }
    if status == 404 {
        return "файл или папка не найдены (или ссылка не открыта для всех)".to_string();
    }
    if status == 403
        && (r == "ratelimitexceeded"
            || r == "userratelimitexceeded"
            || r == "sharingratelimitexceeded")
    {
        return "превышен лимит запросов к Google Диску, повторим позже".to_string();
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        format!("ошибка Google Диска (HTTP {status})")
    } else {
        trimmed.chars().take(240).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_helpers_classify_google_items() {
        let folder = GoogleFile {
            id: "f".into(),
            name: "Папка".into(),
            mime_type: GOOGLE_FOLDER_MIME.into(),
            size: None,
            md5_checksum: None,
            trashed: None,
            shortcut_details: None,
        };
        assert!(folder.is_folder());
        assert!(!folder.is_native_google_doc());
        assert_eq!(folder.size_bytes(), 0);

        let doc = GoogleFile {
            mime_type: "application/vnd.google-apps.document".into(),
            ..folder.clone()
        };
        assert!(doc.is_native_google_doc());

        let shortcut = GoogleFile {
            mime_type: GOOGLE_SHORTCUT_MIME.into(),
            ..folder.clone()
        };
        assert!(shortcut.is_shortcut());
        assert!(!shortcut.is_native_google_doc());

        let file = GoogleFile {
            name: " ".into(),
            mime_type: "video/mp4".into(),
            size: Some("12345".into()),
            ..folder
        };
        assert!(!file.is_folder());
        assert!(!file.is_native_google_doc());
        assert_eq!(file.size_bytes(), 12345);
        assert_eq!(file.display_name(), "unnamed");
    }

    #[tokio::test]
    async fn meta_list_and_download_use_key_header_and_range() {
        use wiremock::matchers::{header, method, path, query_param};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/drive/v3/files/folder123"))
            .and(header("X-Goog-Api-Key", "test-key"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "id": "folder123",
                "name": "Раздачи",
                "mimeType": GOOGLE_FOLDER_MIME
            })))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/drive/v3/files"))
            .and(header("X-Goog-Api-Key", "test-key"))
            .and(query_param("pageToken", "next-1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "files": [
                    {"id": "f1", "name": "video.mp4", "mimeType": "video/mp4",
                     "size": "1024", "md5Checksum": "abc"}
                ]
            })))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/drive/v3/files/f1"))
            .and(header("X-Goog-Api-Key", "test-key"))
            .and(header("range", "bytes=10-"))
            .and(query_param("alt", "media"))
            .respond_with(ResponseTemplate::new(206).set_body_bytes(b"0123456789".to_vec()))
            .expect(1)
            .mount(&server)
            .await;

        let client = GoogleDriveClient::with_base(server.uri());
        assert!(!client.has_key());
        let e = client.meta("folder123").await.unwrap_err();
        assert!(!e.is_retryable());
        assert!(e.to_string().contains("не задан Google API-ключ"));

        client.set_key(Some("  test-key  ".into()));
        assert!(client.has_key());
        let root = client.meta("folder123").await.unwrap();
        assert!(root.is_folder());
        assert_eq!(root.name, "Раздачи");
        let page = client
            .list_folder("folder123", Some("next-1"), 1000)
            .await
            .unwrap();
        assert_eq!(page.files.len(), 1);
        assert_eq!(page.files[0].size_bytes(), 1024);

        let resp = client.download_start("f1", 10).await.unwrap();
        assert_eq!(resp.status().as_u16(), 206);
        let body = resp.bytes().await.unwrap();
        assert_eq!(&body[..], b"0123456789");
    }

    #[tokio::test]
    async fn download_403_quota_is_reported_without_retry() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/drive/v3/files/f1"))
            .respond_with(ResponseTemplate::new(403).set_body_json(serde_json::json!({
                "error": {
                    "code": 403,
                    "message": "The download quota for this file has been exceeded.",
                    "errors": [{"reason": "downloadQuotaExceeded"}]
                }
            })))
            .mount(&server)
            .await;
        let client = GoogleDriveClient::with_base(server.uri());
        client.set_key(Some("test-key".into()));
        let e = client.download_start("f1", 0).await.unwrap_err();
        assert!(!e.is_retryable());
        assert!(e.to_string().contains("квота Google"));
    }

    #[test]
    fn api_errors_are_classified_and_retryable() {
        let bytes = br#"{"error":{"code":403,"message":"The download quota for this file has been exceeded.","errors":[{"reason":"downloadQuotaExceeded"}]}}"#;
        let e = api_error_from_body(403, None, bytes);
        assert!(e.to_string().contains("квота Google"));
        assert!(!e.is_retryable());

        let bytes = br#"{"error":{"code":403,"message":"Rate limit exceeded","errors":[{"reason":"userRateLimitExceeded"}]}}"#;
        let e = api_error_from_body(403, Some(12), bytes);
        assert!(e.is_retryable());
        assert_eq!(e.retry_after(), Some(12));

        let bytes = br#"{"error":{"code":400,"message":"API key not valid. Please pass a valid API key."}}"#;
        let e = api_error_from_body(400, None, bytes);
        assert!(e.to_string().contains("API-ключ Google не принят"));
        assert!(!e.is_retryable());

        let bytes = br#"{"error":{"code":404,"message":"File not found: x."}}"#;
        let e = api_error_from_body(404, None, bytes);
        assert!(e.to_string().contains("не найдены"));
        assert!(e.is_not_found());
    }
}
