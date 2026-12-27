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
//! (`client_id`, при необходимости `client_secret`). Реализация — этап 9.

use serde::{Deserialize, Serialize};

pub const AUTHORIZE_URL: &str = "https://oauth.yandex.ru/authorize";
pub const TOKEN_URL: &str = "https://oauth.yandex.ru/token";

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

    #[test]
    fn authorize_url_encoded() {
        let req = DeviceCodeRequest {
            response_type: "code".into(),
            client_id: "abc".into(),
            device_id: "11111111-2222".into(),
            device_name: "YaDisk Rust".into(),
        };
        let url = req.url();
        assert!(url.starts_with(AUTHORIZE_URL));
        assert!(url.contains("client_id=abc"));
        assert!(url.contains("device_name=YaDisk%20Rust"));
    }
}
