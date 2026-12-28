//! Тесты клиента публичного API Облака Mail.ru (wiremock).

use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};
use yd_api::{ApiError, MailRuClient};

#[tokio::test]
async fn meta_of_file_and_folder() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v2/file"))
        .and(query_param("weblink", "Ab12/Xy34/файл.docx"))
        .and(query_param("api", "2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "status": 200,
            "body": {
                "name": "файл.docx", "type": "file", "kind": "file",
                "weblink": "Ab12/Xy34/файл.docx", "size": 86527,
                "hash": "D70465EB5132A86DFC5563C93F42A40C231D11BB", "mtime": 1788951596
            }
        })))
        .mount(&server)
        .await;

    let client = MailRuClient::with_base(server.uri());
    let meta = client.meta("Ab12/Xy34/файл.docx").await.unwrap();
    assert_eq!(meta.name, "файл.docx");
    assert!(meta.is_file() && !meta.is_dir());
    assert_eq!(meta.size, Some(86527));
    assert_eq!(
        meta.hash.as_deref(),
        Some("D70465EB5132A86DFC5563C93F42A40C231D11BB")
    );
}

#[tokio::test]
async fn folder_listing_parsed_with_total() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v2/folder"))
        .and(query_param("weblink", "1111/AbCdEfGhIj"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "status": 200,
            "body": {
                "name": "Порядок", "type": "folder", "kind": "folder",
                "weblink": "1111/AbCdEfGhIj",
                "count": {"folders": 1, "files": 2},
                "list": [
                    {"name": "sub", "type": "folder", "weblink": "1111/AbCdEfGhIj/sub"},
                    {"name": "a.docx", "type": "file", "size": 100, "hash": "AA",
                     "weblink": "1111/AbCdEfGhIj/a.docx"},
                    {"name": "b.bin", "type": "file", "size": 200, "hash": "BB",
                     "weblink": "1111/AbCdEfGhIj/b.bin"}
                ]
            }
        })))
        .mount(&server)
        .await;

    let client = MailRuClient::with_base(server.uri());
    let page = client.list_folder("1111/AbCdEfGhIj", 0, 500).await.unwrap();
    assert_eq!(page.name, "Порядок");
    assert_eq!(page.total, 3);
    assert_eq!(page.items.len(), 3);
    assert!(page.items[0].is_dir());
    assert_eq!(page.items[2].hash.as_deref(), Some("BB"));
}

#[tokio::test]
async fn not_exists_maps_to_non_retryable_api_error() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v2/file"))
        .respond_with(ResponseTemplate::new(404).set_body_json(serde_json::json!({
            "status": 404,
            "body": {"weblink": {"value": "No00/Pe11", "error": "not_exists"}}
        })))
        .mount(&server)
        .await;

    let client = MailRuClient::with_base(server.uri());
    let err = client.meta("No00/Pe11").await.unwrap_err();
    match &err {
        ApiError::Api { status, code, .. } => {
            assert_eq!(*status, 404);
            assert_eq!(code, "not_exists");
        }
        other => panic!("ожидали Api, получили {other:?}"),
    }
    assert!(!err.is_retryable());
    assert!(err.to_string().contains("не найден"));
}

#[tokio::test]
async fn retry_after_header_is_exposed() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v2/file"))
        .respond_with(
            ResponseTemplate::new(503)
                .insert_header("Retry-After", "7")
                .set_body_json(serde_json::json!({
                    "status": 503,
                    "body": {"error": "temp_unavailable"}
                })),
        )
        .mount(&server)
        .await;

    let client = MailRuClient::with_base(server.uri());
    let err = client.meta("Ab12/Xy34").await.unwrap_err();
    assert!(err.is_retryable());
    assert_eq!(err.status(), Some(503));
    assert_eq!(err.retry_after(), Some(7));
}

#[tokio::test]
async fn dispatcher_gives_download_url() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v2/dispatcher"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "status": 200,
            "body": {"weblink_get": [{"count": 1, "url": "https://cloclo59.cloud.mail.ru/public/TOK/g/no"}]}
        })))
        .mount(&server)
        .await;

    let client = MailRuClient::with_base(server.uri());
    assert_eq!(
        client.weblink_get_base().await.unwrap(),
        "https://cloclo59.cloud.mail.ru/public/TOK/g/no"
    );
    assert_eq!(
        client.file_url("1111/AbCdEfGhIj/файл.docx").await.unwrap(),
        "https://cloclo59.cloud.mail.ru/public/TOK/g/no/1111/AbCdEfGhIj/%D1%84%D0%B0%D0%B9%D0%BB.docx"
    );
}
