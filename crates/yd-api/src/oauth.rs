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

    fn err_from(status: u16, body: &str) -> String {
        #[derive(Deserialize)]
        struct ErrBody {
            error: Option<String>,
            error_description: Option<String>,
        }
        match serde_json::from_str::<ErrBody>(body) {
            Ok(e) => {
                let code = e.error.unwrap_or_else(|| format!("HTTP {status}"));
                match e.error_description {
                    Some(d) if !d.is_empty() => format!("{code}: {d}"),
                    _ => code,
                }
            }
            Err(_) => format!("HTTP {status}: {body}"),
        }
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
                .map_err(|e| format!("разбор ответа: {e}; {body}"))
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
            let tok: OAuthToken =
                serde_json::from_str(&body).map_err(|e| format!("разбор токена: {e}; {body}"))?;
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
                .map_err(|e| format!("разбор токена: {e}; {body}"))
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
            .request_device_code(&app, Some("device-1"), Some("Yadirust"))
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
            device_name: "Yadirust".into(),
        };
        let url = req.url();
        assert!(url.starts_with(AUTHORIZE_URL));
        assert!(url.contains("client_id=abc"));
        assert!(url.contains("device_name=Yadirust"));
    }
}
