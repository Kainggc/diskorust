//! Интеграционные тесты выгрузки на свой Диск на mock-сервере:
//! папка+файл рекурсивно, папки на Диске, overwrite=false → пропуск,
//! ретраи 503, пауза/продолжение, отказ без токена.

use axum::Router;
use axum::body::Body;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, put};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::TcpListener;
use yd_api::DiskClient;
use yd_core::{AppPaths, FileStatus, HashAlgo, Store, TaskOptions, TaskStatus};
use yd_engine::{Command, Engine, EngineConfig, Hasher};

#[derive(Default)]
struct Mock {
    files: HashMap<String, Vec<u8>>,
    folders: HashSet<String>,
    href_calls: u32,
    fail_puts: HashMap<String, u32>,
    fail_hrefs: u32,
    slow_put: bool,
    /// Принятые чанки незавершённых загрузок (по пути).
    uploads: HashMap<String, Vec<u8>>,
    /// Журнал PUT: (путь, Content-Range, размер тела).
    put_log: Vec<(String, Option<String>, usize)>,
    /// 503 для конкретного начала диапазона: (путь, offset) → сколько раз.
    fail_ranges: HashMap<(String, u64), u32>,
    /// 412 Precondition Failed (неверный Content-Range): путь → сколько раз.
    fail_412: HashMap<String, u32>,
    /// 403 Forbidden (устаревшая upload-ссылка): путь → сколько раз.
    stale_hrefs: HashMap<String, u32>,
    /// 400 Bad Request (сессия загрузчика недействительна): путь → сколько раз.
    fail_400_puts: HashMap<String, u32>,
    /// Один раз выдать заведомо недоступную upload-ссылку (обрыв соединения).
    dead_href: Option<String>,
    /// Финальный PUT отвечает 202 Accepted вместо 201.
    accepted_202: HashSet<String>,
    /// Первые N запросов метаданных — 404 (файл ещё не перенесён на Диск).
    meta_not_ready: HashMap<String, u32>,
    /// Отдавать заведомо неверный md5 в метаданных.
    corrupt_md5: HashSet<String>,
    /// Число запросов метаданных GET /v1/disk/resources?fields=size,md5.
    meta_calls: u32,
    /// Число PUT-запросов создания папок.
    folder_calls: u32,
    /// Задержка создания папки (мс) и сколько папок создаётся одновременно.
    folder_delay_ms: u64,
    folder_inflight: u32,
    max_parallel_folders: u32,
    /// Свободное место в ответе `GET /v1/disk` (total, used); по умолчанию много.
    disk_space: Option<(u64, u64)>,
    /// Постоянная ошибка выдачи upload-ссылки: (статус, error, description, раз).
    href_fail: Option<(u16, String, String, u32)>,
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
    if let Some((status, code, desc, times)) = &mut m.href_fail
        && *times > 0
    {
        *times -= 1;
        let (s, c, d) = (*status, code.clone(), desc.clone());
        let status = StatusCode::from_u16(s).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        return (
            status,
            axum::Json(serde_json::json!({"error": c, "description": d})),
        )
            .into_response();
    }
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
    if m.dead_href.is_some() {
        m.href_calls += 1;
        let href = m.dead_href.take().unwrap();
        return axum::Json(serde_json::json!({
            "href": href, "method": "PUT", "templated": false
        }))
        .into_response();
    }
    m.href_calls += 1;
    let href = format!("{}/target?path={path}", st.base);
    axum::Json(serde_json::json!({"href": href, "method": "PUT", "templated": false}))
        .into_response()
}

async fn h_folder(State(st): State<St>, Query(q): Query<HashMap<String, String>>) -> Response {
    let path = q.get("path").cloned().unwrap_or_default();
    let delay_ms = {
        let mut m = st.mock.lock().unwrap();
        m.folder_calls += 1;
        m.folder_inflight += 1;
        if m.folder_inflight > m.max_parallel_folders {
            m.max_parallel_folders = m.folder_inflight;
        }
        m.folder_delay_ms
    };
    if delay_ms > 0 {
        tokio::time::sleep(Duration::from_millis(delay_ms)).await;
    }
    let mut m = st.mock.lock().unwrap();
    m.folder_inflight = m.folder_inflight.saturating_sub(1);
    if m.folders.insert(path.clone()) {
        (
            StatusCode::CREATED,
            axum::Json(serde_json::json!({"path": path})),
        )
            .into_response()
    } else {
        (
            StatusCode::CONFLICT,
            axum::Json(
                serde_json::json!({"error": "DiskPathExistsError", "description": "уже есть"}),
            ),
        )
            .into_response()
    }
}

fn parse_content_range(s: &str) -> Option<(u64, u64, u64)> {
    let rest = s.strip_prefix("bytes ")?;
    let (range, total) = rest.split_once('/')?;
    let (a, b) = range.split_once('-')?;
    Some((a.parse().ok()?, b.parse().ok()?, total.parse().ok()?))
}

fn disk_not_found() -> Response {
    (
        StatusCode::NOT_FOUND,
        axum::Json(serde_json::json!({
            "error": "DiskNotFoundError", "description": "файл не найден"
        })),
    )
        .into_response()
}

async fn h_put(
    State(st): State<St>,
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let path = q.get("path").cloned().unwrap_or_default();
    let range = headers
        .get("content-range")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());
    let range_parsed = match &range {
        Some(r) => parse_content_range(r).ok_or(()),
        None => Ok((0, 0, 0)),
    };
    let start = range_parsed.as_ref().ok().map(|(s, _, _)| *s);

    let slow = st.mock.lock().unwrap().slow_put;
    if slow {
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    let bytes = match axum::body::to_bytes(body, usize::MAX).await {
        Ok(b) => b,
        Err(e) => return (StatusCode::BAD_REQUEST, format!("тело: {e}")).into_response(),
    };

    let mut m = st.mock.lock().unwrap();
    m.put_log.push((path.clone(), range.clone(), bytes.len()));
    if let Some(n) = m.fail_400_puts.get_mut(&path)
        && *n > 0
    {
        *n -= 1;
        return (
            StatusCode::BAD_REQUEST,
            axum::Json(serde_json::json!({
                "error": "BadRequest", "description": "сессия загрузки недействительна"
            })),
        )
            .into_response();
    }
    if let Some(n) = m.stale_hrefs.get_mut(&path)
        && *n > 0
    {
        *n -= 1;
        return (
            StatusCode::FORBIDDEN,
            axum::Json(serde_json::json!({
                "error": "Forbidden", "description": "ссылка устарела"
            })),
        )
            .into_response();
    }
    if let Some(st_off) = start
        && let Some(n) = m.fail_ranges.get_mut(&(path.clone(), st_off))
        && *n > 0
    {
        *n -= 1;
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            axum::Json(serde_json::json!({
                "error": "ServiceUnavailable", "description": "позже"
            })),
        )
            .into_response();
    }
    if let Some(n) = m.fail_puts.get_mut(&path)
        && *n > 0
    {
        *n -= 1;
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            axum::Json(serde_json::json!({
                "error": "ServiceUnavailable", "description": "позже"
            })),
        )
            .into_response();
    }
    if let Some(n) = m.fail_412.get_mut(&path)
        && *n > 0
    {
        *n -= 1;
        return (
            StatusCode::PRECONDITION_FAILED,
            axum::Json(serde_json::json!({
                "error": "PreconditionFailed", "description": "неверный диапазон"
            })),
        )
            .into_response();
    }

    if let Some(_rh) = &range {
        let Ok((a, b, total)) = range_parsed else {
            return (
                StatusCode::PRECONDITION_FAILED,
                axum::Json(serde_json::json!({
                    "error": "PreconditionFailed", "description": "заголовок Content-Range"
                })),
            )
                .into_response();
        };
        let partial_len = m.uploads.get(&path).map(|v| v.len() as u64).unwrap_or(0);
        let expected_len = b.saturating_sub(a) + 1;
        if b < a || a != partial_len || expected_len != bytes.len() as u64 {
            return (
                StatusCode::PRECONDITION_FAILED,
                axum::Json(serde_json::json!({
                    "error": "PreconditionFailed", "description": "диапазон не совпал"
                })),
            )
                .into_response();
        }
        m.uploads
            .entry(path.clone())
            .or_default()
            .extend_from_slice(&bytes);
        if b + 1 >= total {
            let data = m.uploads.remove(&path).unwrap_or_default();
            m.files.insert(path.clone(), data);
            let code = if m.accepted_202.contains(&path) {
                StatusCode::ACCEPTED
            } else {
                StatusCode::CREATED
            };
            return (code, axum::Json(serde_json::json!({"ok": true}))).into_response();
        }
        return (
            StatusCode::ACCEPTED,
            axum::Json(serde_json::json!({"ok": true})),
        )
            .into_response();
    }

    m.files.insert(path.clone(), bytes.to_vec());
    m.uploads.remove(&path);
    let code = if m.accepted_202.contains(&path) {
        StatusCode::ACCEPTED
    } else {
        StatusCode::CREATED
    };
    (code, axum::Json(serde_json::json!({"ok": true}))).into_response()
}

async fn h_meta(State(st): State<St>, Query(q): Query<HashMap<String, String>>) -> Response {
    let path = q.get("path").cloned().unwrap_or_default();
    let mut m = st.mock.lock().unwrap();
    m.meta_calls += 1;
    if let Some(n) = m.meta_not_ready.get_mut(&path)
        && *n > 0
    {
        *n -= 1;
        return disk_not_found();
    }
    let Some(data) = m.files.get(&path).cloned() else {
        return disk_not_found();
    };
    let md5 = if m.corrupt_md5.contains(&path) {
        "00000000000000000000000000000000".to_string()
    } else {
        let mut h = Hasher::new(HashAlgo::Md5);
        h.update(&data);
        h.finalize_hex()
    };
    axum::Json(serde_json::json!({"size": data.len(), "md5": md5})).into_response()
}

async fn h_disk(State(st): State<St>) -> Response {
    let (total, used) = st
        .mock
        .lock()
        .unwrap()
        .disk_space
        .unwrap_or((1_000_000_000_000_000, 0));
    axum::Json(serde_json::json!({"total_space": total, "used_space": used})).into_response()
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
                .route("/v1/disk", get(h_disk))
                .route("/v1/disk/resources", put(h_folder).get(h_meta))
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
        upload_chunk_bytes: 4096,
        ..Default::default()
    };
    Arc::new(Engine::new(store, api, cfg))
}

/// Движок с заданной задержкой ретраев (для проверки смены файла между попытками).
fn engine_with_delay(dir: &std::path::Path, base: &str, chunk: u64, base_ms: u64) -> Arc<Engine> {
    let paths = AppPaths::with_data_dir(dir.join("data"));
    paths.ensure_dirs().unwrap();
    let store = Arc::new(Store::open(paths.db_path()).unwrap());
    let api = DiskClient::with_base(base, Some("tok".into()));
    let cfg = EngineConfig {
        retries: 3,
        retry_base_delay: Duration::from_millis(base_ms),
        retry_max_delay: Duration::from_millis(base_ms * 2),
        upload_chunk_bytes: chunk,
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
        if let Some(st) = engine.status_of(id)
            && st.is_terminal()
        {
            return st;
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
        .handle(Command::StartUpload {
            task_id: id.clone(),
        })
        .await
        .unwrap();
    assert_eq!(
        wait_terminal(&engine, &id, Duration::from_secs(10)).await,
        TaskStatus::Completed
    );

    let m = mock.lock().unwrap();
    assert_eq!(
        m.files.get("/backups/src/a.bin").map(|v| v.len()),
        Some(3000)
    );
    assert_eq!(
        m.files.get("/backups/src/sub/b.bin").map(|v| v.len()),
        Some(5000)
    );
    assert_eq!(
        m.files.get("/backups/extra.bin").map(|v| v.as_slice()),
        Some(&b"hello"[..])
    );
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
        .handle(Command::StartUpload {
            task_id: id.clone(),
        })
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
        .handle(Command::StartUpload {
            task_id: id2.clone(),
        })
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
        .handle(Command::StartUpload {
            task_id: id.clone(),
        })
        .await
        .unwrap();
    assert_eq!(
        wait_terminal(&engine, &id, Duration::from_secs(10)).await,
        TaskStatus::Completed
    );
    let m = mock.lock().unwrap();
    assert_eq!(m.files.get("/r.bin").map(|v| v.len()), Some(2048));
    // href: 503 → повтор → одна успешная ссылка; PUT 503 → повтор с той же
    // ссылкой (ссылка живёт 30 минут, для одного файла она не меняется).
    assert_eq!(m.href_calls, 1);
    assert_eq!(
        m.meta_calls, 1,
        "после загрузки должна быть сверка метаданных"
    );
}

#[tokio::test]
async fn upload_400_requests_fresh_href() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("bad.bin");
    let data = vec![5u8; 512];
    std::fs::write(&f, &data).unwrap();

    let (mock, base) = mock_server();
    mock.lock()
        .unwrap()
        .fail_400_puts
        .insert("/bad.bin".into(), 1);
    let engine = engine_for(dir.path(), &base, Some("tok"));
    let id = engine
        .create_upload_task(vec![f], "/", TaskOptions::default())
        .unwrap();
    engine
        .handle(Command::StartUpload {
            task_id: id.clone(),
        })
        .await
        .unwrap();
    assert_eq!(
        wait_terminal(&engine, &id, Duration::from_secs(10)).await,
        TaskStatus::Completed
    );
    let m = mock.lock().unwrap();
    assert_eq!(
        m.files.get("/bad.bin").map(|v| v.as_slice()),
        Some(&data[..])
    );
    assert_eq!(m.href_calls, 2, "после 400 нужна новая upload-ссылка");
}

#[tokio::test]
async fn upload_network_error_of_single_put_requests_fresh_href() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("net.bin");
    let data = vec![9u8; 512];
    std::fs::write(&f, &data).unwrap();

    // Заведомо закрытый порт: PUT к нему падает сетевой ошибкой (без HTTP-статуса).
    let dead_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let dead_href = format!("http://{}/dead", dead_listener.local_addr().unwrap());
    drop(dead_listener);

    let (mock, base) = mock_server();
    mock.lock().unwrap().dead_href = Some(dead_href);
    let engine = engine_for(dir.path(), &base, Some("tok"));
    let id = engine
        .create_upload_task(vec![f], "/", TaskOptions::default())
        .unwrap();
    engine
        .handle(Command::StartUpload {
            task_id: id.clone(),
        })
        .await
        .unwrap();
    assert_eq!(
        wait_terminal(&engine, &id, Duration::from_secs(10)).await,
        TaskStatus::Completed
    );
    let m = mock.lock().unwrap();
    assert_eq!(
        m.files.get("/net.bin").map(|v| v.as_slice()),
        Some(&data[..])
    );
    assert_eq!(
        m.href_calls, 2,
        "после сетевой ошибки одиночного PUT нужна новая upload-ссылка"
    );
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
        .handle(Command::StartUpload {
            task_id: id.clone(),
        })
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
        assert!(
            t0.elapsed() < Duration::from_secs(5),
            "не дождались запуска"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    tokio::time::sleep(Duration::from_millis(20)).await;
    engine.handle(Command::Pause(id.clone())).await.unwrap();
    wait_for(&engine, &id, TaskStatus::Paused, Duration::from_secs(10)).await;

    // Продолжаем — файл уходит целиком.
    engine.handle(Command::Resume(id.clone())).await.unwrap();
    assert_eq!(
        wait_terminal(&engine, &id, Duration::from_secs(10)).await,
        TaskStatus::Completed
    );
    assert_eq!(
        mock.lock().unwrap().files.get("/p.bin").map(|v| v.len()),
        Some(4096)
    );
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
        .handle(Command::StartUpload {
            task_id: id.clone(),
        })
        .await
        .unwrap_err();
    assert!(err.to_string().contains("не подключён"), "{err}");
    let _ = mock;
}

#[tokio::test]
async fn resumes_upload_from_failed_chunk_with_content_range() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("big.bin");
    let data: Vec<u8> = (0..10_000u32).map(|i| (i * 37 + 11) as u8).collect();
    std::fs::write(&f, &data).unwrap();

    let (mock, base) = mock_server();
    mock.lock()
        .unwrap()
        .fail_ranges
        .insert(("/big.bin".into(), 4096), 1);
    let engine = engine_for(dir.path(), &base, Some("tok"));
    let id = engine
        .create_upload_task(vec![f], "/", TaskOptions::default())
        .unwrap();
    engine
        .handle(Command::StartUpload {
            task_id: id.clone(),
        })
        .await
        .unwrap();
    assert_eq!(
        wait_terminal(&engine, &id, Duration::from_secs(10)).await,
        TaskStatus::Completed
    );
    let m = mock.lock().unwrap();
    assert_eq!(
        m.files.get("/big.bin").map(|v| v.as_slice()),
        Some(&data[..])
    );
    // Чанки: 0..4095 (202), 4096..8191 (503), повтор 4096..8191, 8192..9999 (201).
    let ranges: Vec<(String, String)> = m
        .put_log
        .iter()
        .map(|(p, r, len)| {
            (
                p.clone(),
                format!("{} ({len})", r.as_deref().unwrap_or("—")),
            )
        })
        .collect();
    let off0: Vec<_> = m
        .put_log
        .iter()
        .filter(|(_, r, _)| r.as_deref() == Some("bytes 0-4095/10000"))
        .collect();
    let off4096: Vec<_> = m
        .put_log
        .iter()
        .filter(|(_, r, _)| r.as_deref() == Some("bytes 4096-8191/10000"))
        .collect();
    let off8192: Vec<_> = m
        .put_log
        .iter()
        .filter(|(_, r, _)| r.as_deref() == Some("bytes 8192-9999/10000"))
        .collect();
    assert_eq!(
        off0.len(),
        1,
        "первый чанк не должен повторяться: {ranges:?}"
    );
    assert_eq!(
        off4096.len(),
        2,
        "сбойный чанк должен быть повторён: {ranges:?}"
    );
    assert_eq!(off8192.len(), 1, "последний чанк: {ranges:?}");
    assert_eq!(m.put_log.len(), 4, "журнал PUT: {ranges:?}");
}

#[tokio::test]
async fn stale_upload_link_refreshes_and_restarts_chunked_upload() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("stale.bin");
    let data: Vec<u8> = (0..10_000u32).map(|i| (i * 17 + 3) as u8).collect();
    std::fs::write(&f, &data).unwrap();

    let (mock, base) = mock_server();
    mock.lock()
        .unwrap()
        .stale_hrefs
        .insert("/stale.bin".into(), 1);
    let engine = engine_for(dir.path(), &base, Some("tok"));
    let id = engine
        .create_upload_task(vec![f], "/", TaskOptions::default())
        .unwrap();
    engine
        .handle(Command::StartUpload {
            task_id: id.clone(),
        })
        .await
        .unwrap();
    assert_eq!(
        wait_terminal(&engine, &id, Duration::from_secs(10)).await,
        TaskStatus::Completed
    );
    let m = mock.lock().unwrap();
    assert_eq!(
        m.files.get("/stale.bin").map(|v| v.as_slice()),
        Some(&data[..])
    );
    assert_eq!(
        m.href_calls, 2,
        "после 403 должна быть запрошена новая ссылка"
    );
    let firsts: Vec<_> = m
        .put_log
        .iter()
        .filter(|(_, r, _)| r.as_deref() == Some("bytes 0-4095/10000"))
        .collect();
    assert_eq!(
        firsts.len(),
        2,
        "после устаревшей ссылки файл начинается с нуля"
    );
}

#[tokio::test]
async fn accepted_202_waits_for_disk_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("acc.bin");
    let data = vec![9u8; 3000];
    std::fs::write(&f, &data).unwrap();

    let (mock, base) = mock_server();
    {
        let mut m = mock.lock().unwrap();
        m.accepted_202.insert("/acc.bin".into());
        m.meta_not_ready.insert("/acc.bin".into(), 2);
    }
    let engine = engine_for(dir.path(), &base, Some("tok"));
    let id = engine
        .create_upload_task(vec![f], "/", TaskOptions::default())
        .unwrap();
    engine
        .handle(Command::StartUpload {
            task_id: id.clone(),
        })
        .await
        .unwrap();
    assert_eq!(
        wait_terminal(&engine, &id, Duration::from_secs(10)).await,
        TaskStatus::Completed
    );
    let m = mock.lock().unwrap();
    assert_eq!(
        m.files.get("/acc.bin").map(|v| v.as_slice()),
        Some(&data[..])
    );
    assert!(
        m.meta_calls >= 3,
        "202 требует ожидания метаданных: {}",
        m.meta_calls
    );
}

#[tokio::test]
async fn upload_verification_detects_wrong_md5() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("badmd5.bin");
    std::fs::write(&f, vec![5u8; 1500]).unwrap();

    let (mock, base) = mock_server();
    mock.lock()
        .unwrap()
        .corrupt_md5
        .insert("/badmd5.bin".into());
    let engine = engine_for(dir.path(), &base, Some("tok"));
    let id = engine
        .create_upload_task(vec![f], "/", TaskOptions::default())
        .unwrap();
    engine
        .handle(Command::StartUpload {
            task_id: id.clone(),
        })
        .await
        .unwrap();
    assert_eq!(
        wait_terminal(&engine, &id, Duration::from_secs(10)).await,
        TaskStatus::Failed
    );
    let files = engine.snapshot_files(&id).unwrap();
    assert_eq!(files[0].status, FileStatus::Failed);
    let err = files[0].error.clone().unwrap_or_default();
    assert!(err.contains("проверка на Диске"), "ошибка: {err}");
    assert_eq!(
        mock.lock().unwrap().meta_calls,
        3,
        "GET метаданных повторяется до лимита"
    );
}

#[tokio::test]
async fn local_file_change_between_attempts_fails_upload() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("chg.bin");
    let data = vec![4u8; 2048];
    std::fs::write(&f, &data).unwrap();

    let (mock, base) = mock_server();
    mock.lock().unwrap().fail_puts.insert("/chg.bin".into(), 1);
    let engine = engine_with_delay(dir.path(), &base, 4096, 250);
    let id = engine
        .create_upload_task(vec![f.clone()], "/", TaskOptions::default())
        .unwrap();
    engine
        .handle(Command::StartUpload {
            task_id: id.clone(),
        })
        .await
        .unwrap();

    // Ждём первую попытку PUT (она вернёт 503) и меняем файл (тот же размер).
    let t0 = std::time::Instant::now();
    loop {
        if !mock.lock().unwrap().put_log.is_empty() {
            break;
        }
        assert!(t0.elapsed() < Duration::from_secs(5), "не дождались PUT");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    tokio::time::sleep(Duration::from_millis(20)).await;
    let mut changed = data.clone();
    changed[0] ^= 0xFF;
    std::fs::write(&f, &changed).unwrap();

    assert_eq!(
        wait_terminal(&engine, &id, Duration::from_secs(10)).await,
        TaskStatus::Failed
    );
    let files = engine.snapshot_files(&id).unwrap();
    let err = files[0].error.clone().unwrap_or_default();
    assert!(err.contains("изменился"), "ошибка: {err}");
    assert_eq!(
        mock.lock().unwrap().put_log.len(),
        1,
        "повторная отправка изменённого файла не должна идти"
    );
}

#[tokio::test]
async fn content_range_412_restarts_upload_from_zero() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("cf.bin");
    let data: Vec<u8> = (0..9000u32).map(|i| (i * 23 + 5) as u8).collect();
    std::fs::write(&f, &data).unwrap();

    let (mock, base) = mock_server();
    mock.lock().unwrap().fail_412.insert("/cf.bin".into(), 1);
    let engine = engine_for(dir.path(), &base, Some("tok"));
    let id = engine
        .create_upload_task(vec![f], "/", TaskOptions::default())
        .unwrap();
    engine
        .handle(Command::StartUpload {
            task_id: id.clone(),
        })
        .await
        .unwrap();
    assert_eq!(
        wait_terminal(&engine, &id, Duration::from_secs(10)).await,
        TaskStatus::Completed
    );
    let m = mock.lock().unwrap();
    assert_eq!(
        m.files.get("/cf.bin").map(|v| v.as_slice()),
        Some(&data[..])
    );
    assert_eq!(m.href_calls, 2, "после 412 нужна новая upload-ссылка");
    let firsts: Vec<_> = m
        .put_log
        .iter()
        .filter(|(_, r, _)| r.as_deref() == Some("bytes 0-4095/9000"))
        .collect();
    assert_eq!(firsts.len(), 2, "после 412 файл грузится заново с нуля");
}

#[tokio::test]
async fn folders_are_created_once_and_in_parallel() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src");
    for i in 0..8 {
        let sub = src.join(format!("sub{i}"));
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join("f.bin"), vec![i as u8; 32]).unwrap();
    }
    let (mock, base) = mock_server();
    {
        let mut m = mock.lock().unwrap();
        m.folder_delay_ms = 60;
    }
    let engine = engine_for(dir.path(), &base, Some("tok"));
    let id = engine
        .create_upload_task(
            vec![src.clone()],
            "/backups",
            TaskOptions {
                concurrency: Some(8),
                ..Default::default()
            },
        )
        .unwrap();
    engine
        .handle(Command::StartUpload {
            task_id: id.clone(),
        })
        .await
        .unwrap();
    assert_eq!(
        wait_terminal(&engine, &id, Duration::from_secs(20)).await,
        TaskStatus::Completed
    );
    let m = mock.lock().unwrap();
    // 1 корневая папка + 8 подпапок, каждая ровно один раз (ни файлы, ни ретраи
    // не создают их повторно).
    assert_eq!(
        m.folder_calls, 9,
        "лишние create_folder: {}",
        m.folder_calls
    );
    assert!(
        m.max_parallel_folders >= 2,
        "папки создавались последовательно (max={})",
        m.max_parallel_folders
    );
}

#[tokio::test]
async fn upload_fails_early_when_disk_has_not_enough_space() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("big.bin");
    std::fs::write(&f, vec![7u8; 2000]).unwrap();
    let (mock, base) = mock_server();
    mock.lock().unwrap().disk_space = Some((1000, 950));
    let engine = engine_for(dir.path(), &base, Some("tok"));
    let id = engine
        .create_upload_task(vec![f.clone()], "/backups", TaskOptions::default())
        .unwrap();
    engine
        .handle(Command::StartUpload {
            task_id: id.clone(),
        })
        .await
        .unwrap();
    assert_eq!(
        wait_terminal(&engine, &id, Duration::from_secs(10)).await,
        TaskStatus::Failed
    );
    let t = engine.snapshot_task(&id).unwrap().unwrap();
    let err = t.error.unwrap_or_default();
    assert!(err.contains("недостаточно места на Яндекс.Диске"), "{err}");
    assert!(err.contains("свободно"), "{err}");
    let m = mock.lock().unwrap();
    assert_eq!(m.href_calls, 0);
    assert_eq!(m.folder_calls, 0);
    assert!(m.files.is_empty());
}

#[tokio::test]
async fn upload_423_traffic_limit_is_explained_in_russian() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("a.bin");
    std::fs::write(&f, b"data").unwrap();
    let (mock, base) = mock_server();
    mock.lock().unwrap().href_fail = Some((
        423,
        "UPLOAD_TRAFFIC_LIMIT_EXCEEDED".into(),
        "monthly upload traffic limit exceeded".into(),
        100,
    ));
    let engine = engine_for(dir.path(), &base, Some("tok"));
    let id = engine
        .create_upload_task(vec![f], "/backups", TaskOptions::default())
        .unwrap();
    engine
        .handle(Command::StartUpload {
            task_id: id.clone(),
        })
        .await
        .unwrap();
    assert_eq!(
        wait_terminal(&engine, &id, Duration::from_secs(10)).await,
        TaskStatus::Failed
    );
    let files = engine.snapshot_files(&id).unwrap();
    assert_eq!(files.len(), 1);
    let err = files[0].error.clone().unwrap_or_default();
    assert!(err.contains("месячный лимит загрузки"), "{err}");
    assert!(err.contains("UPLOAD_TRAFFIC_LIMIT_EXCEEDED"), "{err}");
}
