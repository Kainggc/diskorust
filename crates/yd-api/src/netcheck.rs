//! Проверка сетевого подключения: из какой страны и через какой IP
//! приложение фактически ходит в интернет (виден ли VPN/прокси).
//!
//! Запрос делается тем же HTTP-клиентом (и тем же маршрутом), что и запросы
//! к API Яндекс.Диска, поэтому страна/провайдер — это то, что видит Яндекс.

use crate::client::DiskClient;
use crate::error::{ApiError, ApiResult};
use serde::{Deserialize, Serialize};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Гео-сервис по умолчанию (бесплатный, без ключа, HTTPS): ipwho.is.
pub const DEFAULT_GEO_URL: &str =
    "https://ipwho.is/?fields=success,message,ip,country,country_code,city,region,connection";

/// Итог проверки подключения для экрана «О программе»/шапки окна.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConnectionInfo {
    /// IP, который видит интернет (адрес выхода VPN, если он включён).
    pub ip: String,
    /// Название страны (например «Россия»).
    #[serde(default)]
    pub country: String,
    /// Код страны ISO 3166-1 alpha-2 (RU, NL, DE...).
    #[serde(default)]
    pub country_code: String,
    #[serde(default)]
    pub city: Option<String>,
    #[serde(default)]
    pub region: Option<String>,
    /// ISP/организация владельца IP (например «TIME LLC» = сеть VPN).
    #[serde(default)]
    pub org: Option<String>,
    /// Время проверки, Unix ms.
    pub checked_at_ms: i64,
}

impl DiskClient {
    /// Спросить гео-сервис, из какой страны видно наше подключение.
    ///
    /// `geo_url = None` → `DEFAULT_GEO_URL`. Ошибка — если сервис недоступен
    /// (например, VPN режет этот домен); вызывающий просто не показывает блок.
    pub async fn connection_info(&self, geo_url: Option<&str>) -> ApiResult<ConnectionInfo> {
        let url = geo_url.unwrap_or(DEFAULT_GEO_URL);
        let resp = self
            .http_client()
            .get(url)
            .timeout(Duration::from_secs(8))
            .send()
            .await?;
        let status = resp.status();
        let bytes = resp.bytes().await?;
        if !status.is_success() {
            return Err(ApiError::Api {
                status: status.as_u16(),
                code: "GeoService".into(),
                message: String::from_utf8_lossy(&bytes[..bytes.len().min(200)]).into_owned(),
            });
        }
        parse_connection(&bytes, now_ms())
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Разбор ответа ipwho.is. Отдельно — чтобы тестировать без сети.
pub fn parse_connection(body: &[u8], checked_at_ms: i64) -> ApiResult<ConnectionInfo> {
    let v: serde_json::Value = serde_json::from_slice(body)
        .map_err(|e| ApiError::Decode(format!("гео-сервис вернул не JSON: {e}")))?;
    if v.get("success").and_then(|s| s.as_bool()) == Some(false) {
        let msg = v
            .get("message")
            .and_then(|m| m.as_str())
            .unwrap_or("гео-сервис отклонил запрос")
            .to_string();
        return Err(ApiError::Api {
            status: 200,
            code: "GeoRefused".into(),
            message: msg,
        });
    }
    let ip = v
        .get("ip")
        .and_then(|x| x.as_str())
        .ok_or_else(|| ApiError::Decode("в ответе гео-сервиса нет ip".into()))?
        .to_string();
    let conn = v.get("connection");
    let pick = |key: &str| conn.and_then(|c| c.get(key)).and_then(|x| x.as_str()).map(str::to_string);
    let org = pick("org").or_else(|| pick("isp")).or_else(|| pick("asn"));
    Ok(ConnectionInfo {
        ip,
        country: v.get("country").and_then(|x| x.as_str()).unwrap_or("").to_string(),
        country_code: v
            .get("country_code")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string(),
        city: v.get("city").and_then(|x| x.as_str()).map(str::to_string),
        region: v.get("region").and_then(|x| x.as_str()).map(str::to_string),
        org,
        checked_at_ms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ipwho_success() {
        let body = r#"{"ip":"203.0.113.11","success":true,"country":"Россия","country_code":"RU",
            "city":"Москва","region":"Москва","connection":{"asn":12389,"org":"Rostelecom","isp":"Rostelecom"}}"#;
        let info = parse_connection(body.as_bytes(), 777).unwrap();
        assert_eq!(info.ip, "203.0.113.11");
        assert_eq!(info.country, "Россия");
        assert_eq!(info.country_code, "RU");
        assert_eq!(info.org.as_deref(), Some("Rostelecom"));
        assert_eq!(info.checked_at_ms, 777);
    }

    #[test]
    fn parses_ipwho_failure() {
        let body = br#"{"ip":"10.0.0.1","success":false,"message":"Reserved range"}"#;
        let err = parse_connection(body, 1).unwrap_err();
        assert!(err.to_string().contains("Reserved range"), "{err}");
    }
}
