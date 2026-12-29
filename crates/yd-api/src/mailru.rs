//! Клиент публичного API Облака Mail.ru (api v2): обход публичной ссылки
//! и ссылки на скачивание файлов. Только скачивание.
//!
//! Формат (проверено на живом сервисе 28.12.2026):
//! - мета файла/папки: `GET /api/v2/file?weblink=<weblink>&api=2`
//! - листинг папки:    `GET /api/v2/folder?weblink=<weblink>&offset=&limit=&api=2`
//! - адрес хранилища:  `GET /api/v2/dispatcher?api=2&email=<любой>&_=<ts>`
//!   → `body.weblink_get[0].url`; ссылка на файл = `<url>/<weblink>` (UTF-8
//!   percent-encoding, `/` сохраняется). Сервер отвечает 301 на подписанный
//!   URL и поддерживает Range (206 Partial Content).
//! - хэш файла: `SHA1("mrCloud" + содержимое + размер_десятичным_числом)` в
//!   верхнем регистре hex; для файлов < 21 байта — содержимое, дополненное
//!   нулями до 20 байт, в hex.
//! - `tokens/download` теперь требует авторизацию (403) и не используется.

use crate::error::{ApiError, ApiResult};
use serde::{Deserialize, Serialize};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Базовый адрес Облака Mail.ru.
pub const DEFAULT_MAILRU_BASE: &str = "https://cloud.mail.ru";

/// Любой email: dispatcher его не проверяет (проверено на живом сервисе).
const DISPATCHER_EMAIL: &str = "example@mail.ru";

/// Клиент публичного API Облака Mail.ru. Потокобезопасен, клонируется дёшево.
#[derive(Clone)]
pub struct MailRuClient {
    http: reqwest::Client,
    base: String,
    /// Базовый адрес самого клиента — https (боевой режим): ссылку файла из
    /// ответа API принудительно поднимаем до https. У http-базы (локальные
    /// моки в тестах) ссылки не переписываем.
    enforce_https: bool,
}

impl Default for MailRuClient {
    fn default() -> Self {
        Self::new()
    }
}

impl MailRuClient {
    pub fn new() -> Self {
        Self::with_base(DEFAULT_MAILRU_BASE)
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
            .expect("не удалось создать HTTP-клиент Mail.ru");
        let base = base.into().trim_end_matches('/').to_string();
        let enforce_https = base.starts_with("https://");
        Self {
            http,
            base,
            enforce_https,
        }
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    fn api_url(&self, method: &str) -> String {
        format!("{}/api/v2/{method}", self.base)
    }

    async fn get_json(&self, url: &str) -> ApiResult<serde_json::Value> {
        let resp = self
            .http
            .get(url)
            .timeout(Duration::from_secs(30))
            .send()
            .await?;
        let http_status = resp.status();
        let retry_after = resp
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok());
        let bytes = resp.bytes().await?;
        let parsed: Option<MailRuEnvelope> = serde_json::from_slice(&bytes).ok();
        match parsed {
            Some(env) => {
                let status = if env.status != 0 {
                    env.status
                } else {
                    http_status.as_u16()
                };
                if status == 200 && http_status.is_success() {
                    Ok(env.body)
                } else {
                    let (code, message) = error_from_body(&env.body);
                    Err(ApiError::Api {
                        status,
                        code,
                        message,
                        retry_after,
                    })
                }
            }
            None => {
                let snippet = String::from_utf8_lossy(&bytes[..bytes.len().min(200)]).into_owned();
                if http_status.is_success() {
                    Err(ApiError::Decode(format!(
                        "ответ Облака Mail.ru не JSON: {snippet}"
                    )))
                } else {
                    Err(ApiError::Api {
                        status: http_status.as_u16(),
                        code: "HttpError".into(),
                        message: snippet,
                        retry_after,
                    })
                }
            }
        }
    }

    /// Метаданные объекта публичной ссылки (файл или папка).
    pub async fn meta(&self, weblink: &str) -> ApiResult<MailRuMeta> {
        let url = format!(
            "{}?weblink={}&api=2",
            self.api_url("file"),
            encode_weblink(weblink)
        );
        let body = self.get_json(&url).await?;
        serde_json::from_value(body)
            .map_err(|e| ApiError::Decode(format!("метаданные Mail.ru ({weblink}): {e}")))
    }

    /// Страница листинга публичной папки.
    pub async fn list_folder(
        &self,
        weblink: &str,
        offset: u32,
        limit: u32,
    ) -> ApiResult<MailRuPage> {
        let url = format!(
            "{}?weblink={}&offset={}&limit={}&api=2",
            self.api_url("folder"),
            encode_weblink(weblink),
            offset,
            limit
        );
        let body = self.get_json(&url).await?;
        parse_page(&body, weblink)
    }

    /// Базовый URL хранилища для скачивания (`body.weblink_get[0].url`).
    pub async fn weblink_get_base(&self) -> ApiResult<String> {
        let ts = now_ms();
        let url = format!(
            "{}?api=2&email={}&_={}",
            self.api_url("dispatcher"),
            DISPATCHER_EMAIL,
            ts
        );
        let body = self.get_json(&url).await?;
        body.pointer("/weblink_get/0/url")
            .and_then(|v| v.as_str())
            .map(|s| s.trim_end_matches('/').to_string())
            .ok_or_else(|| ApiError::Decode("dispatcher Mail.ru без weblink_get[0].url".into()))
    }

    /// Ссылка на скачивание файла по его weblink: `<weblink_get>/<weblink>`.
    pub async fn file_url(&self, weblink: &str) -> ApiResult<String> {
        let base = self.weblink_get_base().await?;
        // Ссылка файла — только https: если ответ API отдал http:// (или без
        // схемы), повышаем до https, чтобы файл не пошёл по открытому каналу.
        let base = if self.enforce_https {
            force_https(&base)
        } else {
            base
        };
        Ok(format!("{}/{}", base, encode_path(weblink)))
    }
}

/// Привести базовый URL файла к https (см. `MailRuClient::file_url`).
fn force_https(url: &str) -> String {
    let u = url.trim().trim_end_matches('/');
    if let Some(rest) = u.strip_prefix("http://") {
        format!("https://{rest}")
    } else if u.starts_with("https://") {
        u.to_string()
    } else {
        format!("https://{}", u.trim_start_matches('/'))
    }
}

#[derive(Deserialize)]
struct MailRuEnvelope {
    #[serde(default)]
    status: u16,
    #[serde(default)]
    body: serde_json::Value,
}

fn error_from_body(body: &serde_json::Value) -> (String, String) {
    if let Some(err) = body.pointer("/weblink/error").and_then(|v| v.as_str()) {
        let msg = match err {
            "not_exists" => "объект не найден или публичная ссылка закрыта".to_string(),
            "invalid" => "некорректная ссылка Облака Mail.ru".to_string(),
            other => format!("ошибка Облака Mail.ru: {other}"),
        };
        return (err.to_string(), msg);
    }
    if let Some(err) = body.get("error").and_then(|v| v.as_str()) {
        return (err.to_string(), format!("ошибка Облака Mail.ru: {err}"));
    }
    let text = body.to_string();
    (
        "MailRuError".to_string(),
        format!("ошибка Облака Mail.ru: {}", &text[..text.len().min(200)]),
    )
}

/// Метаданные элемента публичной ссылки / листинга.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct MailRuMeta {
    #[serde(default)]
    pub name: String,
    /// `file` или `folder`.
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub size: Option<u64>,
    /// Хэш «mrCloud» (SHA1-производный, верхний регистр hex).
    #[serde(default)]
    pub hash: Option<String>,
    /// Полный weblink элемента (например `Ab12/Xy34/sub/file.docx`).
    #[serde(default)]
    pub weblink: Option<String>,
    #[serde(default)]
    pub mtime: Option<i64>,
}

impl MailRuMeta {
    pub fn is_dir(&self) -> bool {
        self.kind == "folder"
    }

    pub fn is_file(&self) -> bool {
        self.kind == "file"
    }
}

/// Страница листинга публичной папки.
#[derive(Clone, Debug)]
pub struct MailRuPage {
    pub name: String,
    pub weblink: String,
    /// Всего элементов в папке (папки + файлы).
    pub total: u32,
    pub items: Vec<MailRuMeta>,
}

fn parse_page(body: &serde_json::Value, fallback_weblink: &str) -> ApiResult<MailRuPage> {
    let name = body
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let weblink = body
        .get("weblink")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .unwrap_or_else(|| fallback_weblink.to_string());
    let folders = body
        .pointer("/count/folders")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let files = body
        .pointer("/count/files")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let items: Vec<MailRuMeta> = body
        .get("list")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|it| serde_json::from_value(it.clone()).ok())
                .collect()
        })
        .unwrap_or_default();
    Ok(MailRuPage {
        name,
        weblink,
        total: (folders + files) as u32,
        items,
    })
}

/// Percent-encoding для query-параметра `weblink` (UTF-8; `/` тоже кодируется).
pub fn encode_weblink(s: &str) -> String {
    encode_impl(s, false)
}

/// Percent-encoding для пути URL (UTF-8; `/` сохраняется).
pub fn encode_path(s: &str) -> String {
    encode_impl(s, true)
}

fn encode_impl(s: &str, keep_slash: bool) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.as_bytes() {
        let ch = *b;
        let unreserved = ch.is_ascii_alphanumeric() || matches!(ch, b'-' | b'_' | b'.' | b'~');
        if unreserved || (keep_slash && ch == b'/') {
            out.push(ch as char);
        } else {
            out.push_str(&format!("%{ch:02X}"));
        }
    }
    out
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    #[test]
    fn file_url_base_is_upgraded_to_https() {
        assert_eq!(
            super::force_https("http://cloclo1.cloud.mail.ru"),
            "https://cloclo1.cloud.mail.ru"
        );
        assert_eq!(
            super::force_https("https://cloclo1.cloud.mail.ru/"),
            "https://cloclo1.cloud.mail.ru"
        );
        assert_eq!(
            super::force_https("cloclo1.cloud.mail.ru"),
            "https://cloclo1.cloud.mail.ru"
        );
    }

    use super::*;

    #[test]
    fn encodes_weblink_and_path() {
        assert_eq!(encode_weblink("Ab12/Xy34"), "Ab12%2FXy34");
        assert_eq!(
            encode_weblink("Ab12/Xy34/файл.docx"),
            "Ab12%2FXy34%2F%D1%84%D0%B0%D0%B9%D0%BB.docx"
        );
        assert_eq!(
            encode_path("Ab12/Xy34/файл.docx"),
            "Ab12/Xy34/%D1%84%D0%B0%D0%B9%D0%BB.docx"
        );
        assert_eq!(encode_path("a b+c"), "a%20b%2Bc");
    }

    #[test]
    fn parses_folder_page() {
        let body = serde_json::json!({
            "name": "Порядок", "kind": "folder", "weblink": "1111/AbCdEfGhIj", "type": "folder",
            "count": {"folders": 1, "files": 1},
            "list": [
                {"name": "sub", "type": "folder", "weblink": "1111/AbCdEfGhIj/sub", "kind": "folder"},
                {"name": "a.docx", "type": "file", "size": 86527, "hash": "D70465EB",
                 "weblink": "1111/AbCdEfGhIj/a.docx", "kind": "file", "mtime": 1788951596}
            ]
        });
        let page = parse_page(&body, "fallback").unwrap();
        assert_eq!(page.name, "Порядок");
        assert_eq!(page.total, 2);
        assert_eq!(page.items.len(), 2);
        assert!(page.items[0].is_dir());
        assert!(page.items[1].is_file());
        assert_eq!(page.items[1].size, Some(86527));
        assert_eq!(page.items[1].hash.as_deref(), Some("D70465EB"));
    }
}
