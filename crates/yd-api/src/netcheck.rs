//! Проверка подключения «глазами Яндекса»: какой IP и из какой страны видит
//! Яндекс, когда приложение обращается к его API. Так видно, включён ли VPN
//! для трафика к Яндексу или он идёт напрямую (раздельная маршрутизация).
//!
//! - IP клиента берётся с эндпоинта самого Яндекса
//!   `ipv4-internet.yandex.net/api/v0/ip` — обязательно с заголовками
//!   `Origin`/`Referer`, иначе сервис отвечает `"127.0.0.1"`.
//! - Гео по этому IP (страна, город, провайдер) — через `ipwho.is/<ip>`
//!   ТОЛЬКО при явном согласии (`netcheck_external_geo`, по умолчанию выкл.):
//!   запрос отправляет публичный IP пользователя стороннему сервису. Без
//!   согласия возвращается только IP (его видит Яндекс), `geo_skipped = true`.
//!   Если гео-сервис недоступен, возвращается хотя бы IP.

use crate::client::DiskClient;
use crate::error::{ApiError, ApiResult};
use serde::{Deserialize, Serialize};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Эндпоинт Яндекса: IP клиента, каким его видит Яндекс.
pub const DEFAULT_YANDEX_IP_URL: &str = "https://ipv4-internet.yandex.net/api/v0/ip";

/// Гео-сервис по умолчанию (бесплатный, без ключа, HTTPS): ipwho.is.
pub const DEFAULT_GEO_BASE: &str = "https://ipwho.is";

const GEO_FIELDS: &str = "success,message,ip,country,country_code,city,region,connection";

/// Итог проверки: что видит Яндекс (IP + гео по этому IP).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConnectionInfo {
    /// IP, который видит Яндекс (адрес выхода VPN, если трафик к нему через VPN).
    pub ip: String,
    /// Название страны (например «Russian Federation»).
    #[serde(default)]
    pub country: String,
    /// Код страны ISO 3166-1 alpha-2 (RU, NL, DE...).
    #[serde(default)]
    pub country_code: String,
    #[serde(default)]
    pub city: Option<String>,
    #[serde(default)]
    pub region: Option<String>,
    /// ISP/организация владельца IP (например «PJSC Rostelecom» или сеть VPN).
    #[serde(default)]
    pub org: Option<String>,
    /// Время проверки, Unix ms.
    pub checked_at_ms: i64,
    /// Гео не запрашивалось: внешний сервис отключён настройкой (IP не уходил
    /// третьей стороне).
    #[serde(default)]
    pub geo_skipped: bool,
}

impl ConnectionInfo {
    /// Короткая подпись «как видит Яндекс» без IP:
    /// «RU — Москва · PJSC Rostelecom». Страна — кодом (RU, DE…).
    pub fn short_ru(&self) -> String {
        let mut s = if !self.country_code.trim().is_empty() {
            self.country_code.trim().to_string()
        } else {
            self.country.trim().to_string()
        };
        if let Some(city) = self.city.as_deref().filter(|c| !c.is_empty()) {
            s.push_str(&format!(" — {city}"));
        }
        if let Some(org) = self.org.as_deref().filter(|o| !o.is_empty()) {
            if s.is_empty() {
                s = org.to_string();
            } else {
                s.push_str(&format!(" · {org}"));
            }
        }
        if s.is_empty() {
            if self.geo_skipped {
                "гео отключено".to_string()
            } else {
                "не определено".to_string()
            }
        } else {
            s
        }
    }

    /// Строка для шапки окна и CLI (IP скрыт): «Подключение к ЯД: RU — Москва · PJSC Rostelecom».
    pub fn summary_ru(&self) -> String {
        format!("Подключение к ЯД: {}", self.short_ru())
    }
}

impl DiskClient {
    /// Что видит Яндекс: только IP клиента (эндпоинт Яндекса). Внешний
    /// гео-сервис по умолчанию НЕ вызывается — IP не уходит третьим лицам.
    ///
    /// Ошибка — если Яндекс-эндпоинт недоступен.
    pub async fn connection_info(&self) -> ApiResult<ConnectionInfo> {
        self.connection_info_sources(None, None, false).await
    }

    /// То же, но с явным согласием на гео через сторонний сервис
    /// (`netcheck_external_geo`): `true` — публичный IP уходит на `ipwho.is`.
    pub async fn connection_info_with_external_geo(
        &self,
        allow_external_geo: bool,
    ) -> ApiResult<ConnectionInfo> {
        self.connection_info_sources(None, None, allow_external_geo)
            .await
    }

    /// Проверка с подменой адресов сервисов (для тестов).
    #[doc(hidden)]
    pub async fn connection_info_sources(
        &self,
        yandex_ip_url: Option<&str>,
        geo_base: Option<&str>,
        allow_external_geo: bool,
    ) -> ApiResult<ConnectionInfo> {
        let ip = self.yandex_client_ip(yandex_ip_url).await?;
        let mut info = ConnectionInfo {
            ip,
            country: String::new(),
            country_code: String::new(),
            city: None,
            region: None,
            org: None,
            checked_at_ms: now_ms(),
            geo_skipped: !allow_external_geo,
        };
        if allow_external_geo && let Ok(geo) = self.geo_of_ip(&info.ip, geo_base).await {
            info.country = geo.country;
            info.country_code = geo.country_code;
            info.city = geo.city;
            info.region = geo.region;
            info.org = geo.org;
        }
        Ok(info)
    }

    /// IP, который видит Яндекс (эндпоинт самого Яндекса).
    ///
    /// Без заголовков Origin/Referer сервис отвечает `"127.0.0.1"` — поэтому
    /// они передаются всегда. `url = None` → `DEFAULT_YANDEX_IP_URL`.
    pub async fn yandex_client_ip(&self, url: Option<&str>) -> ApiResult<String> {
        let url = url.unwrap_or(DEFAULT_YANDEX_IP_URL);
        let resp = self
            .http_client()
            .get(url)
            .header(reqwest::header::ORIGIN, "https://yandex.ru")
            .header(reqwest::header::REFERER, "https://yandex.ru/internet/")
            .timeout(Duration::from_secs(8))
            .send()
            .await?;
        let status = resp.status();
        let bytes = resp.bytes().await?;
        if !status.is_success() {
            return Err(ApiError::Api {
                status: status.as_u16(),
                code: "YandexIpService".into(),
                message: String::from_utf8_lossy(&bytes[..bytes.len().min(200)]).into_owned(),
                retry_after: None,
            });
        }
        parse_ip_reply(&bytes)
    }

    /// Гео-данные по конкретному IP (`ipwho.is/<ip>`). `geo_base = None` → ipwho.is.
    pub async fn geo_of_ip(&self, ip: &str, geo_base: Option<&str>) -> ApiResult<ConnectionInfo> {
        let base = geo_base
            .unwrap_or(DEFAULT_GEO_BASE)
            .split('?')
            .next()
            .unwrap_or(DEFAULT_GEO_BASE)
            .trim_end_matches('/')
            .to_string();
        let url = format!("{base}/{ip}?fields={GEO_FIELDS}");
        let resp = self
            .http_client()
            .get(&url)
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
                retry_after: None,
            });
        }
        parse_connection(&bytes, now_ms())
    }
}

/// Разбор ответа `ipv4-internet.yandex.net/api/v0/ip`: JSON-строка `"1.2.3.4"`
/// либо голый IP текстом.
pub fn parse_ip_reply(body: &[u8]) -> ApiResult<String> {
    let text = String::from_utf8_lossy(body);
    let t = text.trim();
    if t.is_empty() {
        return Err(ApiError::Decode("пустой ответ сервиса Яндекс-IP".into()));
    }
    if let Ok(s) = serde_json::from_str::<String>(t) {
        let s = s.trim().to_string();
        if !s.is_empty() {
            return Ok(s);
        }
    }
    if t.len() <= 64
        && t.chars()
            .all(|c| c.is_ascii_hexdigit() || c == '.' || c == ':')
    {
        return Ok(t.to_string());
    }
    Err(ApiError::Decode(format!(
        "не удалось разобрать IP от Яндекса: {}",
        &t[..t.len().min(120)]
    )))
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
            retry_after: None,
        });
    }
    let ip = v
        .get("ip")
        .and_then(|x| x.as_str())
        .ok_or_else(|| ApiError::Decode("в ответе гео-сервиса нет ip".into()))?
        .to_string();
    let conn = v.get("connection");
    let pick = |key: &str| {
        conn.and_then(|c| c.get(key))
            .and_then(|x| x.as_str())
            .map(str::to_string)
    };
    let org = pick("org").or_else(|| pick("isp")).or_else(|| pick("asn"));
    Ok(ConnectionInfo {
        ip,
        country: v
            .get("country")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string(),
        country_code: v
            .get("country_code")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string(),
        city: v.get("city").and_then(|x| x.as_str()).map(str::to_string),
        region: v.get("region").and_then(|x| x.as_str()).map(str::to_string),
        org,
        checked_at_ms,
        geo_skipped: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ipwho_success() {
        let body = r#"{"ip":"203.0.113.10","success":true,"country":"Russian Federation","country_code":"RU",
            "city":"Москва","region":"Московская область","connection":{"asn":34137,"org":"PJSC Rostelecom","isp":"PJSC Rostelecom"}}"#;
        let info = parse_connection(body.as_bytes(), 777).unwrap();
        assert_eq!(info.ip, "203.0.113.10");
        assert_eq!(info.country, "Russian Federation");
        assert_eq!(info.country_code, "RU");
        assert_eq!(info.org.as_deref(), Some("PJSC Rostelecom"));
        assert_eq!(info.checked_at_ms, 777);
    }

    #[test]
    fn parses_ipwho_failure() {
        let body = br#"{"ip":"10.0.0.1","success":false,"message":"Reserved range"}"#;
        let err = parse_connection(body, 1).unwrap_err();
        assert!(err.to_string().contains("Reserved range"), "{err}");
    }

    #[test]
    fn parses_yandex_ip_reply() {
        assert_eq!(
            parse_ip_reply(br#""203.0.113.10""#).unwrap(),
            "203.0.113.10"
        );
        assert_eq!(parse_ip_reply(b"203.0.113.10\n").unwrap(), "203.0.113.10");
        assert_eq!(parse_ip_reply(b"2a02:6b8::1").unwrap(), "2a02:6b8::1");
        assert!(parse_ip_reply(b"").is_err());
        assert!(parse_ip_reply(b"<html>error</html>").is_err());
    }

    #[test]
    fn summary_short_without_ip() {
        let info = ConnectionInfo {
            ip: "203.0.113.10".into(),
            country: "Russian Federation".into(),
            country_code: "RU".into(),
            city: Some("Москва".into()),
            region: None,
            org: Some("PJSC Rostelecom".into()),
            checked_at_ms: 1,
            geo_skipped: false,
        };
        assert_eq!(info.short_ru(), "RU — Москва · PJSC Rostelecom");
        assert_eq!(
            info.summary_ru(),
            "Подключение к ЯД: RU — Москва · PJSC Rostelecom"
        );
        assert!(
            !info.summary_ru().contains("203.0.113.10"),
            "IP не должен быть в сводке"
        );
        // гео не ответило — «не определено»
        let bare = ConnectionInfo {
            ip: "203.0.113.10".into(),
            country: String::new(),
            country_code: String::new(),
            city: None,
            region: None,
            org: None,
            checked_at_ms: 1,
            geo_skipped: false,
        };
        assert_eq!(bare.summary_ru(), "Подключение к ЯД: не определено");
        // страна только названием (без кода) — fallback
        let skipped = ConnectionInfo {
            geo_skipped: true,
            ..bare.clone()
        };
        assert_eq!(skipped.short_ru(), "гео отключено");
        assert_eq!(skipped.summary_ru(), "Подключение к ЯД: гео отключено");
        let no_code = ConnectionInfo {
            country: "Russia".into(),
            ..bare
        };
        assert_eq!(no_code.short_ru(), "Russia");
    }
}
