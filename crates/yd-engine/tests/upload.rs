//! Интеграционные тесты выгрузки на свой Диск на mock-сервере:
//! папка+файл рекурсивно, папки на Диске, overwrite=false → пропуск,
//! ретраи 503, пауза/продолжение, отказ без токена.

use axum::body::Body;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, put};
use axum::Router;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::TcpListener;
use yd_api::DiskClient;
use yd_core::{AppPaths, FileStatus, Store, TaskOptions, TaskStatus};
use yd_engine::{Command, Engine, EngineConfig};

#[derive(Default)]
struct Mock {
    files: HashMap<String, Vec<u8>>,
    folders: HashSet<String>,
    href_calls: u32,
    fail_puts: HashMap<String, u32>,
    fail_hrefs: u32,
    slow_put: bool,
}

#[derive(Clone)]
struct St {
    mock: Arc<Mutex<Mock>>,
    base: String,
}

async fn h_href(State(st): State<St>, Query(q): Query<HashMap<String, String>>) -> Response {
    let path = q.get("path").cloned().unwrap_or_default();
    let overwrite = q.get("overwrite").map(|v| v == "true").unwrap_or(false);
    let mut m = st.mock.lock().unwrap();
    if m.fail_hrefs > 0 {
        m.fail_hrefs -= 1;
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            axum::Json(serde_json::json!({"error": "ServiceUnavailable", "description": "позже"})),
        )
            .into_response();
    }
    if !overwrite && m.files.contains_key(&path) {
        return (
            StatusCode::CONFLICT,
            axum::Json(serde_json::json!({
                "error": "DiskPathExistsError", "description": "уже есть"
            })),
        )
            .into_response();
    }
    m.href_calls += 1;
    let href = format!("{}/target?path={path}", st.base);
    axum::Json(serde_json::json!({"href": href, "method": "PUT", "templated": false}))
        .into_response()
}

async fn h_folder(State(st): State<St>, Query(q): Query<HashMap<String, String>>) -> Response {
    let path = q.get("path").cloned().unwrap_or_default();
    let mut m = st.mock.lock().unwrap();
    if m.folders.insert(path.clone()) {
        (StatusCode::CREATED, axum::Json(serde_json::json!({"path": path}))).into_response()
    } else {
        (
            StatusCode::CONFLICT,
            axum::Json(serde_json::json!({"error": "DiskPathExistsError", "description": "уже есть"})),
        )
            .into_response()
    }
}

async fn h_put(
    State(st): State<St>,
    Query(q): Query<HashMap<String, String>>,
    body: Body,
) -> Response {
    let path = q.get("path").cloned().unwrap_or_default();
    let slow = {
        let mut m = st.mock.lock().unwrap();
        if let Some(n) = m.fail_puts.get_mut(&path) {
            if *n > 0 {
                *n -= 1;
                return (
                    StatusCode::SERVICE_UNAVAILABLE,
                    axum::Json(serde_json::json!({"error": "ServiceUnavailable", "description": "позже"})),
                )
                    .into_response();
            }
        }
        m.slow_put
    };
    if slow {
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    let bytes = match axum::body::to_bytes(body, usize::MAX).await {
        Ok(b) => b,
        Err(e) => return (StatusCode::BAD_REQUEST, format!("тело: {e}")).into_response(),
    };
    let mut m = st.mock.lock().unwrap();
    m.files.insert(path, bytes.to_vec());
    (StatusCode::CREATED, axum::Json(serde_json::json!({"ok": true}))).into_response()
}

fn mock_server() -> (Arc<Mutex<Mock>>, String) {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async move {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let base = format!("http://{}", listener.local_addr().unwrap());
            let st = St {
                mock: Arc::new(Mutex::new(Mock::default())),
                base: base.clone(),
            };
            tx.send((st.mock.clone(), base)).ok();
            let app = Router::new()
                .route("/v1/disk/resources/upload", get(h_href))
                .route("/v1/disk/resources", put(h_folder))
                .route("/target", put(h_put))
                .with_state(st);
            axum::serve(listener, app).await.unwrap();
        });
    });
    rx.recv().unwrap()
}

fn engine_for(dir: &std::path::Path, base: &str, token: Option<&str>) -> Arc<Engine> {
    let paths = AppPaths::with_data_dir(dir.join("data"));
    paths.ensure_dirs().unwrap();
    let store = Arc::new(Store::open(paths.db_path()).unwrap());
    let api = DiskClient::with_base(base, token.map(|t| t.to_string()));
    let cfg = EngineConfig {
        retries: 3,
        retry_base_delay: Duration::from_millis(10),
        retry_max_delay: Duration::from_millis(50),
        ..Default::default()
    };
    Arc::new(Engine::new(store, api, cfg))
}

async fn wait_for(engine: &Arc<Engine>, id: &str, want: TaskStatus, timeout: Duration) {
    let t0 = std::time::Instant::now();
    loop {
        if engine.status_of(id) == Some(want) {
            return;
        }
        if t0.elapsed() > timeout {
            panic!(
                "таймаут ожидания {want:?} для {id}; сейчас {:?}",
                engine.status_of(id)
            );
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
}

async fn wait_terminal(engine: &Arc<Engine>, id: &str, timeout: Duration) -> TaskStatus {
    let t0 = std::time::Instant::now();
    loop {
        if let Some(st) = engine.status_of(id) {
            if st.is_terminal() {
                return st;
            }
        }
        if t0.elapsed() > timeout {
            panic!(
                "таймаут ожидания терминального статуса {id}; сейчас {:?}",
                engine.status_of(id)
            );
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
}

#[tokio::test]
async fn upload_folder_and_file_recursively() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src");
    std::fs::create_dir_all(src.join("sub")).unwrap();
    std::fs::create_dir_all(src.join("empty")).unwrap();
    std::fs::write(src.join("a.bin"), vec![1u8; 3000]).unwrap();
    std::fs::write(src.join("sub/b.bin"), vec![2u8; 5000]).unwrap();
    let extra = dir.path().join("extra.bin");
    std::fs::write(&extra, b"hello").unwrap();

    let (mock, base) = mock_server();
    let engine = engine_for(dir.path(), &base, Some("tok"));
    let id = engine
        .create_upload_task(
            vec![src.clone(), extra.clone()],
            "/backups/",
            TaskOptions {
                concurrency: Some(2),
                ..Default::default()
            },
        )
        .unwrap();
    engine
        .handle(Command::StartUpload { task_id: id.clone() })
        .await
        .unwrap();
    assert_eq!(
        wait_terminal(&engine, &id, Duration::from_secs(10)).await,
        TaskStatus::Completed
    );

    let m = mock.lock().unwrap();
    assert_eq!(m.files.get("/backups/src/a.bin").map(|v| v.len()), Some(3000));
    assert_eq!(m.files.get("/backups/src/sub/b.bin").map(|v| v.len()), Some(5000));
    assert_eq!(m.files.get("/backups/extra.bin").map(|v| v.as_slice()), Some(&b"hello"[..]));
    assert!(m.folders.contains("/backups/src"));
    assert!(m.folders.contains("/backups/src/sub"));
    assert!(m.folders.contains("/backups/src/empty"));

    let files = engine.snapshot_files(&id).unwrap();
    assert_eq!(files.len(), 3);
    assert!(files.iter().all(|f| f.status == FileStatus::Done));
    let t = engine.snapshot_task(&id).unwrap().unwrap();
    assert_eq!((t.done_files, t.total_files), (3, 3));
    assert_eq!(t.done_bytes, t.total_bytes);
}

#[tokio::test]
async fn overwrite_false_skips_existing_files() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("x.bin");
    std::fs::write(&f, b"new").unwrap();

    let (mock, base) = mock_server();
    mock.lock()
        .unwrap()
        .files
        .insert("/old.bin".into(), b"old".to_vec());

    // Без перезаписи: файл на Диске уже есть → AlreadyExists, содержимое не тронуто.
    let engine = engine_for(dir.path(), &base, Some("tok"));
    let opts = TaskOptions {
        overwrite_uploads: false,
        ..Default::default()
    };
    // Кладём существующий файл по тому же пути, что и выгружаемый.
    mock.lock()
        .unwrap()
        .files
        .insert("/x.bin".into(), b"old".to_vec());
    let id = engine
        .create_upload_task(vec![f.clone()], "/", opts)
        .unwrap();
    engine
        .handle(Command::StartUpload { task_id: id.clone() })
        .await
        .unwrap();
    assert_eq!(
        wait_terminal(&engine, &id, Duration::from_secs(10)).await,
        TaskStatus::Completed
    );
    let files = engine.snapshot_files(&id).unwrap();
    assert_eq!(files[0].status, FileStatus::AlreadyExists);
    assert_eq!(mock.lock().unwrap().files.get("/x.bin").unwrap(), b"old");

    // С перезаписью — файл заменён.
    let id2 = engine
        .create_upload_task(
            vec![f.clone()],
            "/",
            TaskOptions {
                overwrite_uploads: true,
                ..Default::default()
            },
        )
        .unwrap();
    engine
        .handle(Command::StartUpload { task_id: id2.clone() })
        .await
        .unwrap();
    assert_eq!(
        wait_terminal(&engine, &id2, Duration::from_secs(10)).await,
        TaskStatus::Completed
    );
    assert_eq!(mock.lock().unwrap().files.get("/x.bin").unwrap(), b"new");
}

#[tokio::test]
async fn retries_on_503_and_expired_href() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("r.bin");
    std::fs::write(&f, vec![7u8; 2048]).unwrap();

    let (mock, base) = mock_server();
    {
        let mut m = mock.lock().unwrap();
        m.fail_puts.insert("/r.bin".into(), 1);
        m.fail_hrefs = 1;
    }
    let engine = engine_for(dir.path(), &base, Some("tok"));
    let id = engine
        .create_upload_task(vec![f], "/", TaskOptions::default())
        .unwrap();
    engine
        .handle(Command::StartUpload { task_id: id.clone() })
        .await
        .unwrap();
    assert_eq!(
        wait_terminal(&engine, &id, Duration::from_secs(10)).await,
        TaskStatus::Completed
    );
    let m = mock.lock().unwrap();
    assert_eq!(m.files.get("/r.bin").map(|v| v.len()), Some(2048));
    // href: 503 → ок (1), PUT 503 → свежий href (2) и успешный PUT.
    assert_eq!(m.href_calls, 2);
}

#[tokio::test]
async fn pause_and_resume_upload() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("p.bin");
    std::fs::write(&f, vec![3u8; 4096]).unwrap();

    let (mock, base) = mock_server();
    mock.lock().unwrap().slow_put = true;
    let engine = engine_for(dir.path(), &base, Some("tok"));
    let id = engine
        .create_upload_task(
            vec![f],
            "/",
            TaskOptions {
                concurrency: Some(1),
                ..Default::default()
            },
        )
        .unwrap();
    engine
        .handle(Command::StartUpload { task_id: id.clone() })
        .await
        .unwrap();
    // Ждём начало загрузки и ставим паузу.
    let t0 = std::time::Instant::now();
    loop {
        if engine
            .snapshot_task(&id)
            .unwrap()
            .map(|t| t.status == TaskStatus::Running)
            .unwrap_or(false)
        {
            break;
        }
        assert!(t0.elapsed() < Duration::from_secs(5), "не дождались запуска");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    tokio::time::sleep(Duration::from_millis(20)).await;
    engine
        .handle(Command::Pause(id.clone()))
        .await
        .unwrap();
    wait_for(&engine, &id, TaskStatus::Paused, Duration::from_secs(10)).await;

    // Продолжаем — файл уходит целиком.
    engine
        .handle(Command::Resume(id.clone()))
        .await
        .unwrap();
    assert_eq!(
        wait_terminal(&engine, &id, Duration::from_secs(10)).await,
        TaskStatus::Completed
    );
    assert_eq!(mock.lock().unwrap().files.get("/p.bin").map(|v| v.len()), Some(4096));
}

#[tokio::test]
async fn upload_requires_token() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("t.bin");
    std::fs::write(&f, b"x").unwrap();
    let (mock, base) = mock_server();
    let engine = engine_for(dir.path(), &base, None);
    let id = engine
        .create_upload_task(vec![f], "/", TaskOptions::default())
        .unwrap();
    let err = engine
        .handle(Command::StartUpload { task_id: id.clone() })
        .await
        .unwrap_err();
    assert!(err.to_string().contains("не подключён"), "{err}");
    let _ = mock;
}

