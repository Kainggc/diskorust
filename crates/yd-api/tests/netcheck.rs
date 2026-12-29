//! Проверка запроса «IP глазами Яндекса»: заголовки Origin/Referer и разбор ответа.

use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};
use yd_api::DiskClient;

#[tokio::test]
async fn yandex_ip_request_sends_origin_referer_and_parses_quoted_json() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v0/ip"))
        .and(header("origin", "https://yandex.ru"))
        .and(header("referer", "https://yandex.ru/internet/"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw("\"203.0.113.10\"", "application/json; charset=utf-8"),
        )
        .expect(1)
        .mount(&server)
        .await;

    let client = DiskClient::new();
    let ip = client
        .yandex_client_ip(Some(&format!("{}/api/v0/ip", server.uri())))
        .await
        .unwrap();
    assert_eq!(ip, "203.0.113.10");
}

#[tokio::test]
async fn yandex_ip_http_error_is_an_api_error() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v0/ip"))
        .respond_with(ResponseTemplate::new(503).set_body_string("nope"))
        .mount(&server)
        .await;

    let client = DiskClient::new();
    let err = client
        .yandex_client_ip(Some(&format!("{}/api/v0/ip", server.uri())))
        .await
        .unwrap_err();
    match err {
        yd_api::ApiError::Api { status, .. } => assert_eq!(status, 503),
        other => panic!("ожидали Api, получили {other:?}"),
    }
}

#[tokio::test]
async fn external_geo_is_only_called_with_consent() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v0/ip"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw("\"203.0.113.10\"", "application/json; charset=utf-8"),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/203.0.113.10"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            r#"{"ip":"203.0.113.10","success":true,"country":"Russian Federation","country_code":"RU","city":"Москва","connection":{"org":"PJSC Rostelecom"}}"#,
            "application/json; charset=utf-8",
        ))
        .mount(&server)
        .await;

    let client = DiskClient::new();
    let ip_url = format!("{}/api/v0/ip", server.uri());
    let geo_base = server.uri();

    let off = client
        .connection_info_sources(Some(&ip_url), Some(&geo_base), false)
        .await
        .unwrap();
    assert_eq!(off.ip, "203.0.113.10");
    assert!(off.geo_skipped);
    assert!(off.country.is_empty());
    let reqs = server.received_requests().await.unwrap_or_default();
    let geo_count = reqs
        .iter()
        .filter(|r| r.url.path() == "/203.0.113.10")
        .count();
    assert_eq!(geo_count, 0, "без согласия гео не запрашивается");

    let on = client
        .connection_info_sources(Some(&ip_url), Some(&geo_base), true)
        .await
        .unwrap();
    assert!(!on.geo_skipped);
    assert_eq!(on.country_code, "RU");
    assert_eq!(on.city.as_deref(), Some("Москва"));
    let reqs = server.received_requests().await.unwrap_or_default();
    let geo_count = reqs
        .iter()
        .filter(|r| r.url.path() == "/203.0.113.10")
        .count();
    assert_eq!(geo_count, 1);
}
