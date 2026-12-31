//! Интеграционные тесты контрольного API: авторизация, задачи через
//! ControlClient, папка по умолчанию и выбор другой папки, настройки.

use axum::Router;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, put};
use md5::{Digest, Md5};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use yd_core::AppPaths;
use yd_service::{
    AppService, ControlClient, ControlError, CreateDownloadRequest, CreateUploadRequest,
    ErrorEnvelope, SettingsPatch,
};

// ---------- мини-мок Яндекс.Диска ----------

#[derive(Clone)]
struct MockState {
    base: Arc<Mutex<String>>,
    data: Arc<Vec<u8>>,
    md5: String,
    uploaded: Arc<Mutex<HashMap<String, Vec<u8>>>>,
}

fn gen_data(len: usize, seed: u8) -> Vec<u8> {
    (0..len)
        .map(|i| ((i as u32 * 13 + seed as u32 * 5) % 251) as u8)
        .collect()
}

async fn start_mock(data: Vec<u8>) -> String {
    let mut h = Md5::new();
    h.update(&data);
    let state = MockState {
        base: Arc::new(Mutex::new(String::new())),
        data: Arc::new(data),
        md5: hex::encode(h.finalize()),
        uploaded: Arc::new(Mutex::new(HashMap::new())),
    };
    let app = Router::new()
        .route("/v1/disk/public/resources", get(m_resources))
        .route("/v1/disk/public/resources/download", get(m_href))
        .route("/file", get(m_file))
        .route("/v1/disk", get(m_disk))
        .route("/v1/disk/resources", get(m_remote).put(m_folder))
        .route("/v1/disk/resources/upload", get(m_upload_href))
        .route("/v1/disk/resources/publish", put(m_publish))
        .route("/v1/disk/resources/unpublish", put(m_unpublish))
        .route("/upload_target", put(m_upload_put))
        .with_state(state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base = format!("http://{addr}");
    *state.base.lock().unwrap() = base.clone();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    base
}

async fn m_resources(State(st): State<MockState>) -> Response {
    // Корень — папка "share" с одним файлом a.txt (и пустой папкой вложенной нет).
    axum::Json(serde_json::json!({
        "name": "share",
        "type": "dir",
        "path": "/",
        "_embedded": {
            "items": [
                { "name": "a.txt", "type": "file", "path": "/a.txt", "size": st.data.len(),
                  "md5": st.md5, "mime_type": "text/plain" }
            ],
            "limit": 1000, "offset": 0, "total": 1, "path": "/"
        }
    }))
    .into_response()
}

fn authed(headers: &HeaderMap) -> bool {
    headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .map(|v| v == "OAuth goodtoken")
        .unwrap_or(false)
}

async fn m_disk(State(_st): State<MockState>, headers: HeaderMap) -> Response {
    if !authed(&headers) {
        return (
            StatusCode::UNAUTHORIZED,
            axum::Json(serde_json::json!({
                "error": "UnauthorizedError",
                "description": "Неверный OAuth-токен"
            })),
        )
            .into_response();
    }
    axum::Json(serde_json::json!({
        "total_space": 10_737_418_240u64,
        "used_space": 1_073_741_824u64,
        "trashed_size": 0,
        "user": {"login": "tester", "display_name": "Тестер"}
    }))
    .into_response()
}

async fn m_remote(
    State(st): State<MockState>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    if !authed(&headers) {
        return (StatusCode::UNAUTHORIZED, "no").into_response();
    }
    let path = q.get("path").cloned().unwrap_or_else(|| "/".to_string());
    if q.get("fields").map(|s| s == "size,md5").unwrap_or(false) {
        // Проверка результата выгрузки: размер и md5 загруженного файла.
        let m = st.uploaded.lock().unwrap();
        if let Some(data) = m.get(&path) {
            let mut h = Md5::new();
            h.update(data);
            return axum::Json(serde_json::json!({
                "size": data.len(),
                "md5": hex::encode(h.finalize())
            }))
            .into_response();
        }
        return (
            StatusCode::NOT_FOUND,
            axum::Json(serde_json::json!({"error": "DiskNotFoundError", "description": "нет"})),
        )
            .into_response();
    }
    if q.contains_key("fields") {
        // Запрос публичных атрибутов ресурса (public_key/public_url).
        let key = format!("PUB{}", path.len());
        return axum::Json(serde_json::json!({
            "path": path,
            "public_key": key,
            "public_url": format!("https://yadi.sk/d/{key}")
        }))
        .into_response();
    }
    axum::Json(serde_json::json!({
        "name": "disk", "type": "dir", "path": path,
        "_embedded": {
            "items": [
                {"name": "file.txt", "type": "file", "path": "disk:/file.txt", "size": 123, "md5": "abc"}
            ],
            "limit": 100, "offset": 0, "total": 1, "path": path
        }
    }))
    .into_response()
}

async fn m_href(
    State(st): State<MockState>,
    Query(_q): Query<HashMap<String, String>>,
) -> Response {
    let base = st.base.lock().unwrap().clone();
    axum::Json(serde_json::json!({
        "href": format!("{base}/file"), "method": "GET", "templated": false
    }))
    .into_response()
}

async fn m_file(State(st): State<MockState>) -> Response {
    (StatusCode::OK, st.data.as_ref().clone()).into_response()
}

async fn m_folder(State(_st): State<MockState>, headers: HeaderMap) -> Response {
    if !authed(&headers) {
        return (StatusCode::UNAUTHORIZED, "no").into_response();
    }
    (
        StatusCode::CREATED,
        axum::Json(serde_json::json!({"ok": true})),
    )
        .into_response()
}

async fn m_upload_href(
    State(st): State<MockState>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    if !authed(&headers) {
        return (StatusCode::UNAUTHORIZED, "no").into_response();
    }
    let path = q.get("path").cloned().unwrap_or_default();
    let base = st.base.lock().unwrap().clone();
    axum::Json(serde_json::json!({
        "href": format!("{base}/upload_target?path={path}"),
        "method": "PUT",
        "templated": false
    }))
    .into_response()
}

async fn m_publish(
    State(_st): State<MockState>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    if !authed(&headers) {
        return (StatusCode::UNAUTHORIZED, "no").into_response();
    }
    let path = q.get("path").cloned().unwrap_or_default();
    axum::Json(serde_json::json!({
        "href": format!("/v1/disk/resources?path={path}"),
        "method": "GET",
        "templated": false
    }))
    .into_response()
}

async fn m_unpublish(State(_st): State<MockState>, headers: HeaderMap) -> Response {
    if !authed(&headers) {
        return (StatusCode::UNAUTHORIZED, "no").into_response();
    }
    axum::Json(serde_json::json!({
        "href": "/v1/disk/resources",
        "method": "GET",
        "templated": false
    }))
    .into_response()
}

async fn m_upload_put(
    State(st): State<MockState>,
    Query(q): Query<HashMap<String, String>>,
    body: axum::body::Body,
) -> Response {
    let path = q.get("path").cloned().unwrap_or_default();
    match axum::body::to_bytes(body, usize::MAX).await {
        Ok(b) => {
            st.uploaded.lock().unwrap().insert(path, b.to_vec());
            (
                StatusCode::CREATED,
                axum::Json(serde_json::json!({"ok": true})),
            )
                .into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, format!("тело: {e}")).into_response(),
    }
}

// ---------- тесты ----------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn auth_required_and_status_ok() {
    let dir = tempfile::tempdir().unwrap();
    let paths = AppPaths::with_data_dir(dir.path().join("data"));
    let svc = AppService::with_options(paths.clone(), None, false).unwrap();
    let server = svc.start_control().await.unwrap();
    let base = format!("http://127.0.0.1:{}", server.port());
    let http = reqwest::Client::new();

    // Без токена — 401 и конверт ошибки.
    let r = http
        .get(format!("{base}/api/v1/status"))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
    let env: ErrorEnvelope = r.json().await.unwrap();
    assert_eq!(env.error.code, "unauthorized");

    // Неверный токен — тоже 401.
    let r = http
        .get(format!("{base}/api/v1/status"))
        .bearer_auth("wrong-token")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);

    // Через ControlClient по control.json — 200.
    let client = ControlClient::discover(&paths.control_json()).unwrap();
    let st = client.status().await.unwrap();
    assert_eq!(st.api_version, 1);
    assert_eq!(st.concurrency, 16);
    assert_eq!(st.active_tasks, 0);
    assert!(!st.app_version.is_empty());

    // Без токена на другом маршруте — тоже 401.
    let r = http
        .get(format!("{base}/api/v1/tasks"))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);

    server.stop().await;
    assert!(
        !paths.control_json().exists(),
        "control.json должен удаляться при остановке"
    );
    let err = client.status().await.unwrap_err();
    assert!(matches!(
        err,
        ControlError::Http(_) | ControlError::Api { .. }
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn client_download_default_folder_and_settings() {
    let data = gen_data(4096, 1);
    let mock_base = start_mock(data.clone()).await;
    let dir = tempfile::tempdir().unwrap();
    let paths = AppPaths::with_data_dir(dir.path().join("data"));
    let svc = AppService::with_options(paths.clone(), Some(mock_base), false).unwrap();
    let server = svc.start_control().await.unwrap();
    let client = ControlClient::discover(&paths.control_json()).unwrap();

    // 1) Настройки: папка по умолчанию + частичное обновление.
    let custom_default = dir.path().join("Мои загрузки");
    let resp = client
        .patch_settings(&SettingsPatch {
            default_dest_dir: Some(custom_default.clone()),
            concurrency: Some(4),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(resp.default_dest_dir, custom_default);
    assert_eq!(resp.settings.concurrency, 4);
    let got = client.get_settings().await.unwrap();
    assert_eq!(
        got.settings.default_dest_dir.as_deref(),
        Some(custom_default.as_path())
    );
    assert_eq!(got.default_dest_dir, custom_default);

    // 2) Задача без dest_dir уходит в папку по умолчанию.
    let accepted = client
        .add_download(&CreateDownloadRequest {
            url: "https://disk.yandex.ru/d/TESTKEY".into(),
            dest_dir: None,
            concurrency: None,
            verify: Some(true),
        })
        .await
        .unwrap();
    let id = accepted.task_id.clone();
    let detail = wait_done(&client, &id).await;
    assert_eq!(detail.task.dest_dir, custom_default);
    assert_eq!(detail.files.len(), 1);
    assert_eq!(
        std::fs::read(custom_default.join("share/a.txt")).unwrap(),
        data
    );

    // 3) Список задач и статус.
    let tasks = client.list_tasks().await.unwrap();
    assert!(tasks.iter().any(|t| t.id == id));
    let st = client.status().await.unwrap();
    assert_eq!(st.active_tasks, 0);
    // 3б) Очередь через API: лимит, пустые списки после завершения.
    let q = client.queue().await.unwrap();
    assert_eq!(q.limit, 2);
    assert!(q.active.is_empty());
    assert!(q.waiting.is_empty());
    let pa = client.pause_all().await.unwrap();
    assert_eq!(pa.affected, 0);
    let ra = client.resume_all().await.unwrap();
    assert_eq!(ra.affected, 0);

    // 4) Другая папка — явный выбор dest_dir.
    let other_dir = dir.path().join("Другая папка");
    let accepted2 = client
        .add_download(&CreateDownloadRequest {
            url: "https://disk.yandex.ru/d/TESTKEY".into(),
            dest_dir: Some(other_dir.clone()),
            concurrency: Some(2),
            verify: Some(false),
        })
        .await
        .unwrap();
    let d2 = wait_done(&client, &accepted2.task_id).await;
    assert_eq!(d2.task.dest_dir, other_dir);
    assert_eq!(std::fs::read(other_dir.join("share/a.txt")).unwrap(), data);

    // 5) Verify-only по команде из API.
    client.verify_task(&id).await.unwrap();
    let detail = wait_terminal(&client, &id).await;
    assert_eq!(detail.task.status, yd_core::TaskStatus::Completed);

    // 6) Ошибки: неизвестная задача → 404, выгрузка без токена → 400, плохая ссылка → 400.
    match client.get_task("no-such-task").await.unwrap_err() {
        ControlError::Api { status, .. } => assert_eq!(status, 404),
        other => panic!("ожидали 404, получили {other:?}"),
    }
    match client.pause_task("no-such-task").await.unwrap_err() {
        ControlError::Api { status, .. } => assert_eq!(status, 404),
        other => panic!("ожидали 404, получили {other:?}"),
    }
    match client
        .add_upload(&CreateUploadRequest {
            paths: vec![custom_default.clone()],
            dest_dir: "/".into(),
            overwrite: None,
            concurrency: None,
        })
        .await
        .unwrap_err()
    {
        ControlError::Api { status, body } => {
            assert_eq!(status, 400);
            assert!(body.contains("не подключён"), "{body}");
        }
        other => panic!("ожидали 400 (нет токена), получили {other:?}"),
    }
    match client
        .add_download(&CreateDownloadRequest {
            url: "https://example.com/not-a-yadisk-link".into(),
            dest_dir: None,
            concurrency: None,
            verify: None,
        })
        .await
        .unwrap_err()
    {
        ControlError::Api { status, body } => {
            assert_eq!(status, 400);
            assert!(body.contains("bad_request"), "{body}");
        }
        other => panic!("ожидали 400, получили {other:?}"),
    }

    // 7) Удаление задачи.
    client.remove_task(&id).await.unwrap();
    match client.get_task(&id).await.unwrap_err() {
        ControlError::Api { status, .. } => assert_eq!(status, 404),
        other => panic!("ожидали 404 после удаления, получили {other:?}"),
    }

    // Неверный токен у клиента — 401.
    let bad = ControlClient::new(format!("http://127.0.0.1:{}", server.port()), "bad");
    match bad.status().await.unwrap_err() {
        ControlError::Api { status, .. } => assert_eq!(status, 401),
        other => panic!("ожидали 401, получили {other:?}"),
    }

    server.stop().await;
    drop(svc);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn upload_file_via_control_api() {
    let mock_base = start_mock(gen_data(16, 1)).await;
    let dir = tempfile::tempdir().unwrap();
    let paths = AppPaths::with_data_dir(dir.path().join("data"));
    let svc = AppService::with_options(paths.clone(), Some(mock_base), false).unwrap();
    let server = svc.start_control().await.unwrap();
    let client = ControlClient::discover(&paths.control_json()).unwrap();

    let f = dir.path().join("upl.txt");
    std::fs::write(&f, b"upl-data").unwrap();
    let req = || CreateUploadRequest {
        paths: vec![f.clone()],
        dest_dir: "/backups".into(),
        overwrite: None,
        concurrency: None,
    };

    // Без токена — 400 «не подключён».
    match client.add_upload(&req()).await.unwrap_err() {
        ControlError::Api { status, body } => {
            assert_eq!(status, 400);
            assert!(body.contains("не подключён"), "{body}");
        }
        other => panic!("ожидали 400, получили {other:?}"),
    }

    // Подключаем аккаунт, создаём папку на Диске и выгружаем файл.
    client.set_token("goodtoken").await.unwrap();
    client
        .create_remote_folder("/backups/подпапка")
        .await
        .unwrap();
    let accepted = client.add_upload(&req()).await.unwrap();
    let d = wait_done(&client, &accepted.task_id).await;
    assert_eq!(d.task.status, yd_core::TaskStatus::Completed);
    assert_eq!(d.files.len(), 1);
    assert_eq!(d.files[0].status, yd_core::FileStatus::Done);
    assert_eq!(d.files[0].remote_path, "/backups/upl.txt");
    assert_eq!(d.files[0].bytes_done, 8);

    // Публичная ссылка на выгруженный файл и снятие с публикации.
    let pub_resp = client.publish_task(&accepted.task_id).await.unwrap();
    assert_eq!(pub_resp.links.len(), 1);
    assert_eq!(pub_resp.links[0].path, "/backups/upl.txt");
    assert!(
        pub_resp.links[0].url.starts_with("https://yadi.sk/d/"),
        "{}",
        pub_resp.links[0].url
    );
    assert!(pub_resp.links[0].public_key.is_some());
    client.unpublish_task(&accepted.task_id).await.unwrap();

    // Задачу убираем за собой.
    client.remove_task(&accepted.task_id).await.unwrap();
    let _ = server;
}

async fn wait_terminal(client: &ControlClient, id: &str) -> yd_service::TaskDetail {
    let t0 = std::time::Instant::now();
    loop {
        let d = client.get_task(id).await.unwrap();
        if d.task.status.is_terminal() {
            return d;
        }
        assert!(
            t0.elapsed() < Duration::from_secs(15),
            "таймаут ожидания задачи {id}, статус {:?}",
            d.task.status
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
}

async fn wait_done(client: &ControlClient, id: &str) -> yd_service::TaskDetail {
    let d = wait_terminal(client, id).await;
    assert_eq!(
        d.task.status,
        yd_core::TaskStatus::Completed,
        "задача не завершилась успешно: {:?}, ошибка: {:?}",
        d.task.status,
        d.task.error
    );
    d
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn account_token_flow_and_remote_listing() {
    let mock_base = start_mock(gen_data(1000, 1)).await;
    let dir = tempfile::tempdir().unwrap();
    let paths = AppPaths::with_data_dir(dir.path().join("data"));
    let svc = AppService::with_options(paths.clone(), Some(mock_base), false).unwrap();
    let server = svc.start_control().await.unwrap();
    let client = ControlClient::discover(&paths.control_json()).unwrap();

    // Пока токена нет — аккаунт не подключён, список своего диска недоступен.
    let acc = client.account().await.unwrap();
    assert!(!acc.connected);
    assert!(!acc.token_present);
    assert!(acc.account.is_none());
    match client.list_remote("/", 100, 0).await.unwrap_err() {
        ControlError::Api { status, body } => {
            assert_eq!(status, 400);
            assert!(body.contains("no_token"), "{body}");
        }
        other => panic!("ожидали 400 no_token, получили {other:?}"),
    }

    // Неверный токен отклоняется, аккаунт не подключается.
    match client.set_token("bad-token").await.unwrap_err() {
        ControlError::Api { status, body } => {
            assert_eq!(status, 400);
            assert!(body.contains("bad_token"), "{body}");
        }
        other => panic!("ожидали 400 bad_token, получили {other:?}"),
    }
    assert!(!client.account().await.unwrap().connected);

    // Верный токен подключает аккаунт.
    let acc = client.set_token("  goodtoken  ").await.unwrap();
    assert!(acc.connected);
    assert!(acc.token_present);
    let info = acc.account.expect("данные аккаунта");
    assert_eq!(
        info.user.as_ref().and_then(|u| u.login.as_deref()),
        Some("tester")
    );
    assert_eq!(info.total_space, 10_737_418_240);
    assert_eq!(info.used_space, 1_073_741_824);

    // account() теперь тоже подключён, list_remote отдаёт содержимое папки.
    let acc = client.account().await.unwrap();
    assert!(acc.connected);
    let meta = client.list_remote("/", 100, 0).await.unwrap();
    assert!(meta.is_dir());
    let items = meta.embedded.expect("_embedded").items;
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].name.as_deref(), Some("file.txt"));
    assert_eq!(items[0].size, Some(123));

    // Выход — токен убран, аккаунт отключён.
    let out = client.logout().await.unwrap();
    assert!(!out.connected);
    assert!(!out.token_present);
    let acc = client.account().await.unwrap();
    assert!(!acc.connected);
    assert!(!acc.token_present);

    server.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn update_check_via_control_api() {
    // Мини-мок GitHub Releases.
    let route = format!("/repos/{}/releases/latest", yd_api::GITHUB_REPO);
    let app = Router::new().route(
        &route,
        get(|| async {
            axum::Json(serde_json::json!({
                "tag_name": "v9.9.9",
                "html_url": "https://github.com/redgitor/diskorust/releases/tag/v9.9.9",
                "body": "## Что нового\n- проверка обновлений",
                "published_at": "2027-01-01T00:00:00Z",
                "assets": [{"name": "diskorust.zip"}]
            }))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let dir = tempfile::tempdir().unwrap();
    let paths = AppPaths::with_data_dir(dir.path().join("data"));
    let svc = AppService::with_options(paths.clone(), None, false).unwrap();
    svc.set_update_base(Some(format!("http://{addr}")));
    let server = svc.start_control().await.unwrap();
    let client = ControlClient::discover(&paths.control_json()).unwrap();

    let u = client.check_updates().await.unwrap();
    assert_eq!(u.current, env!("CARGO_PKG_VERSION"));
    assert_eq!(u.latest, "9.9.9");
    assert!(u.has_update);
    assert_eq!(
        u.url,
        "https://github.com/redgitor/diskorust/releases/tag/v9.9.9"
    );
    assert_eq!(u.assets, vec!["diskorust.zip".to_string()]);
    assert!(u.notes.contains("проверка обновлений"));
    // Время проверки сохранилось (для автопроверки раз в сутки).
    let s = client.get_settings().await.unwrap();
    assert!(s.settings.last_update_check.unwrap_or(0) > 0);

    // Галка «проверять при запуске» ходит через SettingsPatch.
    let s = client
        .patch_settings(&SettingsPatch {
            check_updates_on_start: Some(false),
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(!s.settings.check_updates_on_start);
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn settings_api_does_not_leak_oauth_secret() {
    let dir = tempfile::tempdir().unwrap();
    let paths = AppPaths::with_data_dir(dir.path().join("data"));
    let svc = AppService::with_options(paths.clone(), None, false).unwrap();
    let server = svc.start_control().await.unwrap();
    let client = ControlClient::discover(&paths.control_json()).unwrap();

    let r = client
        .patch_settings(&SettingsPatch {
            oauth_client_id: Some("cid".into()),
            oauth_client_secret: Some("s3cr3t-value".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    // В ответе PATCH и в GET секрета нет — только признак.
    assert!(r.settings.oauth_client_secret.is_none());
    assert!(r.oauth_client_secret_set);
    let s = client.get_settings().await.unwrap();
    assert!(s.settings.oauth_client_secret.is_none());
    assert!(s.oauth_client_secret_set);
    assert_eq!(s.settings.oauth_client_id.as_deref(), Some("cid"));
    // В самом сервисе секрет сохранён (его использует вход по коду).
    assert_eq!(
        svc.settings().oauth_client_secret.as_deref(),
        Some("s3cr3t-value")
    );
    // Сырой JSON ответа не содержит значения секрета.
    let http = reqwest::Client::new();
    let info: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(paths.control_json()).unwrap()).unwrap();
    let tok = info["token"].as_str().unwrap().to_string();
    let raw = http
        .get(format!(
            "http://127.0.0.1:{}/api/v1/settings",
            server.port()
        ))
        .bearer_auth(tok)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(
        !raw.contains("s3cr3t-value"),
        "секрет в сыром ответе API: {raw}"
    );
    // Пустая строка очищает секрет — признак сбрасывается.
    let r = client
        .patch_settings(&SettingsPatch {
            oauth_client_secret: Some(String::new()),
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(!r.oauth_client_secret_set);
    assert!(r.settings.oauth_client_secret.is_none());
    server.stop().await;
}
