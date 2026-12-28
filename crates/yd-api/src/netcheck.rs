//! Проверка сетевого подключения: из какой страны и через какой IP
//! приложение фактически ходит в интернет (виден ли VPN/прокси) и — отдельно —
//! какой IP видит сам Яндекс (при раздельной маршрутизации VPN эти адреса
//! различаются: например, Яндекс идёт напрямую, а остальное — через VPN).
//!
//! Запросы идут тем же HTTP-клиентом, что и запросы к API Яндекс.Диска.
//! IP «глазами Яндекса» берётся с его собственного эндпоинта
//! `ipv4-internet.yandex.net/api/v0/ip` (обязательно с Origin/Referer —
//! без них сервис отвечает `"127.0.0.1"`).

use crate::client::DiskClient;
use crate::error::{ApiError, ApiResult};
use serde::{Deserialize, Serialize};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Гео-сервис по умолчанию (бесплатный, без ключа, HTTPS): ipwho.is.
pub const DEFAULT_GEO_URL: &str =
    "https://ipwho.is/?fields=success,message,ip,country,country_code,city,region,connection";

/// Эндпоинт Яндекса, возвращающий IP клиента, каким его видит Яндекс.
pub const DEFAULT_YANDEX_IP_URL: &str = "https://ipv4-internet.yandex.net/api/v0/ip";

const GEO_FIELDS: &str = "success,message,ip,country,country_code,city,region,connection";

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
    /// IP, который видит Яндекс (может отличаться от `ip` при раздельной
    /// маршрутизации VPN).
    #[serde(default)]
    pub yandex_ip: Option<String>,
    #[serde(default)]
    pub yandex_country: Option<String>,
    #[serde(default)]
    pub yandex_country_code: Option<String>,
    #[serde(default)]
    pub yandex_city: Option<String>,
    #[serde(default)]
    pub yandex_org: Option<String>,
    /// Время проверки, Unix ms.
    pub checked_at_ms: i64,
}

impl ConnectionInfo {
    /// Яндекс видит другой IP, чем «интернет вообще» → трафик к Яндексу идёт
    /// другим маршрутом (например, Яндекс напрямую, остальное — через VPN).
    pub fn yandex_differs(&self) -> bool {
        matches!(&self.yandex_ip, Some(y) if self.ip.as_str() != y.as_str())
    }

    /// Короткая строка для шапки окна и CLI.
    pub fn summary_ru(&self) -> String {
        let org = self.org.as_deref().unwrap_or("—");
        let main = match self.city.as_deref().filter(|c| !c.is_empty() && *c != self.country) {
            Some(city) => format!(
                "{} ({}) — {}, {} · {}",
                self.country, self.country_code, city, self.ip, org
            ),
            None => format!(
                "{} ({}) · {} · {}",
                self.country, self.country_code, self.ip, org
            ),
        };
        match &self.yandex_ip {
            Some(yip) if self.yandex_differs() => {
                let ycountry = self.yandex_country.as_deref().unwrap_or("—");
                let ycode = self.yandex_country_code.as_deref().unwrap_or("");
                let yorg = self.yandex_org.as_deref().unwrap_or("—");
                format!(
                    "Яндекс напрямую: {} ({}) · {} · {}   |   интернет (VPN): {}",
                    ycountry, ycode, yip, yorg, main
                )
            }
            // Тот же IP — один маршрут на всё.
            Some(_) => main,
            None => format!("{}   |   Яндекс: не удалось проверить", main),
        }
    }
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
        let mut info = parse_connection(&bytes, now_ms())?;

        // Что видит Яндекс: отдельный запрос на его эндпоинт (с Origin/Referer).
        if let Ok(yip) = self.yandex_client_ip(None).await {
            if yip != info.ip {
                if let Ok(mut ygeo) = self.geo_of_ip(&yip, geo_url).await {
                    info.yandex_country = Some(ygeo.country);
                    info.yandex_country_code = Some(ygeo.country_code);
                    info.yandex_city = ygeo.city.take();
                    info.yandex_org = ygeo.org.take();
                }
            }
            info.yandex_ip = Some(yip);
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
            });
        }
        parse_ip_reply(&bytes)
    }

    /// Гео-данные по конкретному IP (`ipwho.is/<ip>`). `geo_url` — тот же
    /// базовый адрес, что и в `connection_info` (None → ipwho.is).
    pub async fn geo_of_ip(&self, ip: &str, geo_url: Option<&str>) -> ApiResult<ConnectionInfo> {
        let base = geo_url
            .unwrap_or(DEFAULT_GEO_URL)
            .split('?')
            .next()
            .unwrap_or("https://ipwho.is")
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
    if t.len() <= 64 && t.chars().all(|c| c.is_ascii_hexdigit() || c == '.' || c == ':') {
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
        yandex_ip: None,
        yandex_country: None,
        yandex_country_code: None,
        yandex_city: None,
        yandex_org: None,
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

    #[test]
    fn parses_yandex_ip_reply() {
        assert_eq!(parse_ip_reply(br#""203.0.113.10""#).unwrap(), "203.0.113.10");
        assert_eq!(parse_ip_reply(b"203.0.113.10\n").unwrap(), "203.0.113.10");
        assert_eq!(parse_ip_reply(b"2a02:6b8::1").unwrap(), "2a02:6b8::1");
        assert!(parse_ip_reply(b"").is_err());
        assert!(parse_ip_reply(b"<html>error</html>").is_err());
    }

    fn sample_info() -> ConnectionInfo {
        ConnectionInfo {
            ip: "198.51.100.7".into(),
            country: "Germany".into(),
            country_code: "DE".into(),
            city: Some("Frankfurt am Main".into()),
            region: None,
            org: Some("NetCrafters OU".into()),
            yandex_ip: None,
            yandex_country: None,
            yandex_country_code: None,
            yandex_city: None,
            yandex_org: None,
            checked_at_ms: 1,
        }
    }

    #[test]
    fn summary_same_route_and_unchecked() {
        let mut info = sample_info();
        assert!(!info.yandex_differs());
        let s = info.summary_ru();
        assert!(s.contains("Germany (DE)") && s.contains("198.51.100.7"));
        assert!(!s.contains("Яндекс напрямую"));
        // не удалось проверить Яндекс
        info.yandex_ip = None;
        assert!(info.summary_ru().contains("не удалось проверить"));
        // тот же IP — один маршрут
        let mut info2 = sample_info();
        info2.yandex_ip = Some("198.51.100.7".into());
        assert!(!info2.yandex_differs());
        assert!(!info2.summary_ru().contains("Яндекс напрямую"));
    }

    #[test]
    fn summary_split_route() {
        let mut info = sample_info();
        info.yandex_ip = Some("203.0.113.10".into());
        info.yandex_country = Some("Russian Federation".into());
        info.yandex_country_code = Some("RU".into());
        info.yandex_city = Some("Moscow".into());
        info.yandex_org = Some("PJSC Rostelecom".into());
        assert!(info.yandex_differs());
        let s = info.summary_ru();
        assert!(s.contains("Яндекс напрямую"), "{s}");
        assert!(s.contains("Russian Federation (RU)"), "{s}");
        assert!(s.contains("203.0.113.10"), "{s}");
        assert!(s.contains("PJSC Rostelecom"), "{s}");
        assert!(s.contains("интернет (VPN): Germany (DE)"), "{s}");
        assert!(s.contains("198.51.100.7"), "{s}");
    }
}
