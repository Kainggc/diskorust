//! OAuth Яндекс ID — поток «код подтверждения» (device flow).
//!
//! Схема (https://yandex.ru/dev/id/doc/ru/codes/screen-code):
//! 1. Приложение открывает `https://oauth.yandex.ru/authorize?response_type=code&client_id=<id>&device_id=<uuid>&device_name=<имя>`
//!    в браузере; Яндекс показывает пользователю код подтверждения.
//! 2. Пользователь вводит код на `https://oauth.yandex.ru/verification_code`.
//! 3. Приложение опрашивает `https://oauth.yandex.ru/token` (POST, grant_type=authorization_code)
//!    и получает OAuth-токен.
//!
//! Требуется зарегистрированное приложение Яндекс OAuth с правом «Доступ к Диску»
//! (`client_id`; `client_secret` необязателен и передаётся, только если задан).
//!
//! Про PKCE: Яндекс поддерживает `code_challenge`/`code_verifier` в сценарии
//! authorization code (`authorize?response_type=code` → `/token` с `code`),
//! но не в используемом здесь screen-code-oauth (`POST /device/code`,
//! `grant_type=device_code`) — в документации Яндекса для device flow
//! параметров PKCE нет, поэтому здесь они не применяются. Секрет приложения
//! не обязателен: запросы `/device/code` его не содержат, а в `/token`
//! `client_secret` добавляется только при наличии в настройках.
//!
//! После получения токена Яндекс отдаёт `refresh_token` и `expires_in`;
//! `OAuthClient::refresh_token` обменивает refresh-токен на новый access-токен
//! (`grant_type=refresh_token`).

use serde::{Deserialize, Serialize};

pub const AUTHORIZE_URL: &str = "https://oauth.yandex.ru/authorize";
pub const TOKEN_URL: &str = "https://oauth.yandex.ru/token";
/// Device flow: запрос кодов подтверждения и страница ввода кода.
pub const DEVICE_CODE_URL: &str = "https://oauth.yandex.ru/device/code";
pub const DEVICE_VERIFICATION_URL: &str = "https://oauth.yandex.ru/device";

/// Данные приложения OAuth, которые вводит/хранит пользователь.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OAuthApp {
    pub client_id: String,
    /// Нужен, если в приложении включён секрет.
    pub client_secret: Option<String>,
}

/// Фокус (интервал опроса), который Яндекс вернул при запросе кода.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DeviceCodeRequest {
    pub response_type: String,
    pub client_id: String,
    pub device_id: String,
    pub device_name: String,
}

impl DeviceCodeRequest {
    pub fn url(&self) -> String {
        // Строка запроса собирается без секретов: client_id и device_id.
        format!(
            "{}?response_type=code&client_id={}&device_id={}&device_name={}",
            AUTHORIZE_URL,
            urlencode(&self.client_id),
            urlencode(&self.device_id),
            urlencode(&self.device_name),
        )
    }
}

/// Токен, полученный от Яндекс OAuth.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OAuthToken {
    pub access_token: String,
    #[serde(default)]
    pub token_type: Option<String>,
    #[serde(default)]
    pub expires_in: Option<u64>,
    /// Refresh-токен (Яндекс отдаёт его вместе с access-токеном; срок жизни
    /// refresh-токена совпадает со сроком жизни access-токена).
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub scope: Option<String>,
}

/// Ответ `POST /device/code`: коды для устройства и пользователя.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DeviceCode {
    pub device_code: String,
    pub user_code: String,
    #[serde(default)]
    pub verification_url: Option<String>,
    #[serde(default = "default_interval")]
    pub interval: u64,
    #[serde(default)]
    pub expires_in: Option<u64>,
}

fn default_interval() -> u64 {
    5
}

impl DeviceCode {
    /// Адрес страницы, где пользователь вводит код. Принимается только
    /// https на `oauth.yandex.ru` (без логина/пароля и нестандартного порта):
    /// чужой или подменённый `verification_url` из ответа игнорируется.
    pub fn verify_url(&self) -> String {
        if let Some(raw) = self.verification_url.as_deref() {
            let raw = raw.trim();
            if let Ok(u) = reqwest::Url::parse(raw)
                && u.scheme() == "https"
                && u.host_str() == Some("oauth.yandex.ru")
                && u.port().is_none()
                && u.username().is_empty()
                && u.password().is_none()
                && !raw.contains('\n')
                && !raw.contains('\r')
                && u.path().starts_with('/')
            {
                return raw.to_string();
            }
        }
        DEVICE_VERIFICATION_URL.to_string()
    }
}

/// Результат опроса токена по device flow.
#[derive(Clone, Debug)]
pub enum TokenPoll {
    /// Пользователь ещё не ввёл код/не подтвердил (`authorization_pending`).
    Pending,
    /// Сервер просит опрашивать реже (RFC 8628 `slow_down`): интервал
    /// увеличивается на 5 секунд и далее используется увеличенный.
    SlowDown,
    Token(OAuthToken),
}

/// Клиент Яндекс OAuth для device flow (ввод кода на странице Яндекса).
#[derive(Clone)]
pub struct OAuthClient {
    http: reqwest::Client,
    base: String,
}

impl OAuthClient {
    pub fn new(http: reqwest::Client) -> Self {
        Self {
            http,
            base: "https://oauth.yandex.ru".to_string(),
        }
    }

    /// Для тестов/мок-сервера: произвольный базовый адрес OAuth.
    pub fn with_base(http: reqwest::Client, base: impl Into<String>) -> Self {
        Self {
            http,
            base: base.into().trim_end_matches('/').to_string(),
        }
    }

    /// Код ошибки OAuth: только короткий безопасный идентификатор
    /// (`invalid_grant`, `authorization_pending`, …), иначе `None`.
    fn safe_error_code(raw: &str) -> Option<String> {
        let s = raw.trim();
        if s.is_empty()
            || s.len() > 64
            || (s.len() >= 20 && s.chars().any(|c| c.is_ascii_digit()))
            || !s
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        {
            return None;
        }
        Some(s.to_string())
    }

    /// Текст `error_description` для журнала/интерфейса: без управляющих
    /// символов, ссылок и токеноподобных фрагментов, с ограничением длины.
    fn sanitize_detail(raw: &str) -> String {
        let mut words: Vec<String> = Vec::new();
        for word in raw.split_whitespace() {
            let lower = word.to_ascii_lowercase();
            let core: String = word
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ':' | '.'))
                .collect();
            let is_url = lower.starts_with("http://") || lower.starts_with("https://");
            let looks_like_secret = lower.contains("access_token")
                || lower.contains("refresh_token")
                || lower.contains("client_secret")
                || lower.contains("bearer")
                || lower.contains("token=")
                || (core.len() >= 20
                    && core.chars().filter(|c| c.is_ascii_alphanumeric()).count() >= 14);
            let piece = if is_url {
                "<ссылка>".to_string()
            } else if looks_like_secret {
                "<скрыто>".to_string()
            } else {
                word.chars()
                    .map(|c| if c.is_control() { ' ' } else { c })
                    .collect::<String>()
            };
            words.push(piece);
        }
        let joined = words.join(" ");
        let mut out: String = joined.chars().take(240).collect();
        if joined.chars().count() > 240 {
            out.push('…');
        }
        out
    }

    /// Ошибка без сырого тела ответа: только HTTP-статус, код `error` и
    /// отфильтрованный `error_description` (N-8/N-22 — токены не утекают).
    fn err_from(status: u16, body: &str) -> String {
        if body.trim().is_empty() {
            return format!("HTTP {status}: пустой ответ OAuth");
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
            return format!("HTTP {status}: не-JSON ответ OAuth (тело скрыто)");
        };
        let code = v
            .get("error")
            .and_then(|x| x.as_str())
            .and_then(Self::safe_error_code);
        let desc = v
            .get("error_description")
            .and_then(|x| x.as_str())
            .map(Self::sanitize_detail)
            .filter(|s| !s.is_empty());
        match (code, desc) {
            (Some(c), Some(d)) => format!("HTTP {status}: {c}: {d}"),
            (Some(c), None) => format!("HTTP {status}: {c}"),
            (None, Some(d)) => format!("HTTP {status}: {d}"),
            (None, None) => format!("HTTP {status}: OAuth-ошибка без описания"),
        }
    }

    /// Ошибка разбора успешного ответа: только вид ошибки и позиция в JSON,
    /// без тела и без значения поля (оно может быть токеном).
    fn parse_error(what: &str, status: u16, e: &serde_json::Error) -> String {
        let kind = match e.classify() {
            serde_json::error::Category::Io => "ошибка чтения",
            serde_json::error::Category::Syntax => "синтаксическая ошибка JSON",
            serde_json::error::Category::Data => "структура ответа не подходит",
            serde_json::error::Category::Eof => "неожиданный конец JSON",
        };
        format!(
            "разбор {what} (HTTP {status}): {kind}, строка {}, столбец {}",
            e.line(),
            e.column()
        )
    }

    /// Запросить коды подтверждения (device_code + user_code).
    pub async fn request_device_code(
        &self,
        app: &OAuthApp,
        device_id: Option<&str>,
        device_name: Option<&str>,
    ) -> Result<DeviceCode, String> {
        let mut form: Vec<(String, String)> = vec![("client_id".into(), app.client_id.clone())];
        if let Some(d) = device_id {
            form.push(("device_id".into(), d.to_string()));
        }
        if let Some(n) = device_name {
            form.push(("device_name".into(), n.to_string()));
        }
        let resp = self
            .http
            .post(format!("{}/device/code", self.base))
            .form(&form)
            .send()
            .await
            .map_err(|e| format!("сеть: {e}"))?;
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        if status.is_success() {
            serde_json::from_str::<DeviceCode>(&body)
                .map_err(|e| Self::parse_error("ответа с кодами", status.as_u16(), &e))
        } else {
            Err(Self::err_from(status.as_u16(), &body))
        }
    }

    /// Один запрос токена по `device_code` (`grant_type=device_code`).
    pub async fn poll_token(&self, app: &OAuthApp, device_code: &str) -> Result<TokenPoll, String> {
        let mut form: Vec<(&str, String)> = vec![
            ("grant_type", "device_code".to_string()),
            ("code", device_code.to_string()),
            ("client_id", app.client_id.clone()),
        ];
        if let Some(s) = app.client_secret.as_deref()
            && !s.is_empty()
        {
            form.push(("client_secret", s.to_string()));
        }
        let resp = self
            .http
            .post(format!("{}/token", self.base))
            .form(&form)
            .send()
            .await
            .map_err(|e| format!("сеть: {e}"))?;
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        if status.is_success() {
            let tok: OAuthToken = serde_json::from_str(&body)
                .map_err(|e| Self::parse_error("токена", status.as_u16(), &e))?;
            return Ok(TokenPoll::Token(tok));
        }
        #[derive(Deserialize)]
        struct ErrCode {
            error: Option<String>,
        }
        let code = serde_json::from_str::<ErrCode>(&body)
            .ok()
            .and_then(|e| e.error);
        match code.as_deref() {
            Some("authorization_pending") => Ok(TokenPoll::Pending),
            Some("slow_down") => Ok(TokenPoll::SlowDown),
            _ => Err(Self::err_from(status.as_u16(), &body)),
        }
    }

    /// Обновить access-токен по refresh-токену (`grant_type=refresh_token`).
    /// `client_secret` необязателен (передаётся, если задан).
    pub async fn refresh_token(
        &self,
        app: &OAuthApp,
        refresh_token: &str,
    ) -> Result<OAuthToken, String> {
        let mut form: Vec<(&str, String)> = vec![
            ("grant_type", "refresh_token".to_string()),
            ("refresh_token", refresh_token.to_string()),
            ("client_id", app.client_id.clone()),
        ];
        if let Some(s) = app.client_secret.as_deref()
            && !s.is_empty()
        {
            form.push(("client_secret", s.to_string()));
        }
        let resp = self
            .http
            .post(format!("{}/token", self.base))
            .form(&form)
            .send()
            .await
            .map_err(|e| format!("сеть: {e}"))?;
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        if status.is_success() {
            serde_json::from_str::<OAuthToken>(&body)
                .map_err(|e| Self::parse_error("токена", status.as_u16(), &e))
        } else {
            Err(Self::err_from(status.as_u16(), &body))
        }
    }
}

fn urlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn device_flow_request_and_poll() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/device/code"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "device_code": "dev123",
                "user_code": "h5nbcr6c",
                "verification_url": "https://oauth.yandex.ru/device",
                "interval": 5,
                "expires_in": 300
            })))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/token"))
            .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
                "error": "authorization_pending",
                "error_description": "пользователь ещё не ввёл код"
            })))
            .up_to_n_times(1)
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "access_token": "AQAAA_token",
                "token_type": "bearer",
                "expires_in": 31536000
            })))
            .mount(&server)
            .await;

        let oc = OAuthClient::with_base(reqwest::Client::new(), server.uri());
        let app = OAuthApp {
            client_id: "cid".into(),
            client_secret: Some("sec".into()),
        };
        let dc = oc
            .request_device_code(&app, Some("device-1"), Some("Diskorust"))
            .await
            .unwrap();
        assert_eq!(dc.user_code, "h5nbcr6c");
        assert_eq!(dc.device_code, "dev123");
        assert_eq!(dc.verify_url(), "https://oauth.yandex.ru/device");
        let first = oc.poll_token(&app, "dev123").await.unwrap();
        assert!(matches!(first, TokenPoll::Pending));
        let second = oc.poll_token(&app, "dev123").await.unwrap();
        match second {
            TokenPoll::Token(t) => assert_eq!(t.access_token, "AQAAA_token"),
            TokenPoll::Pending | TokenPoll::SlowDown => panic!("ожидали токен"),
        }
    }

    #[tokio::test]
    async fn refresh_token_exchange_and_parsing() {
        use wiremock::matchers::{body_string_contains, method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/token"))
            .and(body_string_contains("grant_type=refresh_token"))
            .and(body_string_contains("refresh_token=1%3Aold"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "access_token": "AQAAA_new",
                "refresh_token": "1:new",
                "expires_in": 31536000,
                "token_type": "bearer"
            })))
            .expect(1)
            .mount(&server)
            .await;
        let oc = OAuthClient::with_base(reqwest::Client::new(), server.uri());
        let app = OAuthApp {
            client_id: "cid".into(),
            client_secret: None,
        };
        let tok = oc.refresh_token(&app, "1:old").await.unwrap();
        assert_eq!(tok.access_token, "AQAAA_new");
        assert_eq!(tok.refresh_token.as_deref(), Some("1:new"));
        assert_eq!(tok.expires_in, Some(31536000));
    }

    #[tokio::test]
    async fn poll_token_returns_slow_down() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/token"))
            .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
                "error": "slow_down",
                "error_description": "слишком частые запросы"
            })))
            .expect(1)
            .mount(&server)
            .await;
        let oc = OAuthClient::with_base(reqwest::Client::new(), server.uri());
        let app = OAuthApp {
            client_id: "cid".into(),
            client_secret: None,
        };
        let r = oc.poll_token(&app, "dev123").await.unwrap();
        assert!(matches!(r, TokenPoll::SlowDown));
    }

    const TOKEN_MARKER: &str = "AQAAA_SECRET_TOKEN_MARKER_1234567890";

    #[test]
    fn error_text_hides_body_and_token_marker() {
        // Не-JSON тело: только статус, тело целиком не попадает.
        let raw = format!("<html>{TOKEN_MARKER}</html>");
        let e = OAuthClient::err_from(502, &raw);
        assert!(e.contains("HTTP 502"));
        assert!(e.contains("не-JSON"));
        assert!(!e.contains(TOKEN_MARKER), "e={e}");

        // JSON-ошибка: код сохраняется, описание фильтруется.
        let body = format!(
            r#"{{"error":"invalid_grant","error_description":"refresh_token {TOKEN_MARKER} Bad Request https://example.test/x"}}"#
        );
        let e = OAuthClient::err_from(400, &body);
        assert!(e.contains("HTTP 400"), "e={e}");
        assert!(e.contains("invalid_grant"), "e={e}");
        assert!(e.contains("Bad Request"), "e={e}");
        assert!(e.contains("<скрыто>"), "e={e}");
        assert!(e.contains("<ссылка>"), "e={e}");
        assert!(!e.contains(TOKEN_MARKER), "e={e}");
        assert!(!e.contains("https://"), "e={e}");

        // Токен в поле error не превращается в код ошибки.
        let body = format!(r#"{{"error":"{TOKEN_MARKER}"}}"#);
        let e = OAuthClient::err_from(400, &body);
        assert!(e.contains("HTTP 400"));
        assert!(!e.contains(TOKEN_MARKER), "e={e}");

        // Пустое тело.
        let e = OAuthClient::err_from(500, "  ");
        assert!(e.contains("HTTP 500"));
        assert!(e.contains("пустой"));
    }

    #[tokio::test]
    async fn success_parse_errors_do_not_leak_token_body() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        let bad_token = format!(
            r#"{{"access_token":"{TOKEN_MARKER}","token_type":"bearer","expires_in":"not-a-number"}}"#
        );
        Mock::given(method("POST"))
            .and(path("/token"))
            .respond_with(ResponseTemplate::new(200).set_body_string(bad_token.clone()))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/device/code"))
            .respond_with(ResponseTemplate::new(200).set_body_string(format!(
                r#"{{"device_code":"{TOKEN_MARKER}","user_code":"u","interval":"oops"}}"#
            )))
            .mount(&server)
            .await;

        let oc = OAuthClient::with_base(reqwest::Client::new(), server.uri());
        let app = OAuthApp {
            client_id: "cid".into(),
            client_secret: None,
        };

        let err = oc.refresh_token(&app, "1:old").await.unwrap_err();
        assert!(err.contains("разбор токена"), "err={err}");
        assert!(err.contains("HTTP 200"), "err={err}");
        assert!(!err.contains(TOKEN_MARKER), "err={err}");
        assert!(!err.contains("access_token"), "err={err}");

        let err = oc.poll_token(&app, "dev").await.unwrap_err();
        assert!(err.contains("разбор токена"), "err={err}");
        assert!(!err.contains(TOKEN_MARKER), "err={err}");

        let err = oc.request_device_code(&app, None, None).await.unwrap_err();
        assert!(err.contains("разбор ответа с кодами"), "err={err}");
        assert!(!err.contains(TOKEN_MARKER), "err={err}");
    }

    #[test]
    fn verify_url_accepts_only_yandex_https() {
        let mk = |u: Option<&str>| DeviceCode {
            device_code: "d".into(),
            user_code: "u".into(),
            verification_url: u.map(|s| s.to_string()),
            interval: 5,
            expires_in: None,
        };
        assert_eq!(
            mk(Some("https://oauth.yandex.ru/device")).verify_url(),
            "https://oauth.yandex.ru/device"
        );
        assert_eq!(
            mk(Some("https://oauth.yandex.ru/device?x=1")).verify_url(),
            "https://oauth.yandex.ru/device?x=1"
        );
        for bad in [
            Some("http://oauth.yandex.ru/device"),
            Some("https://evil.example/device"),
            Some("https://oauth.yandex.ru.evil.example/device"),
            Some("https://user@oauth.yandex.ru/device"),
            Some("https://oauth.yandex.ru:8443/device"),
            Some("javascript:alert(1)"),
            None,
        ] {
            assert_eq!(mk(bad).verify_url(), DEVICE_VERIFICATION_URL, "bad={bad:?}");
        }
    }

    #[test]
    fn authorize_url_encoded() {
        let req = DeviceCodeRequest {
            response_type: "code".into(),
            client_id: "abc".into(),
            device_id: "11111111-2222".into(),
            device_name: "Diskorust".into(),
        };
        let url = req.url();
        assert!(url.starts_with(AUTHORIZE_URL));
        assert!(url.contains("client_id=abc"));
        assert!(url.contains("device_name=Diskorust"));
    }
}
