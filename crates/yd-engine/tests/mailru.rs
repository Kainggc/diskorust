//! Интеграционные тесты скачивания из Облака Mail.ru (публичная ссылка,
//! api v2) на локальном mock-сервере: дерево с пагинацией, хэш «mrCloud»,
//! Range-докачка, порча байта, 404 без ретраев, verify-only.

use axum::Router;
use axum::body::Body;
use axum::extract::{Path as AxPath, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use sha1::{Digest, Sha1};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;
use tokio::net::TcpListener;
use yd_api::{DiskClient, MailRuClient};
use yd_core::{FileStatus, Store, TaskOptions, TaskStatus};
use yd_engine::{Command, Engine, EngineConfig};

// ---------- хэш «mrCloud» ----------

fn mrcloud_hash(data: &[u8]) -> String {
    if data.len() < 21 {
        let mut head = [0u8; 20];
        head[..data.len()].copy_from_slice(data);
        return hex::encode(head).to_uppercase();
    }
    let mut h = Sha1::new();
    h.update(b"mrCloud");
    h.update(data);
    h.update(data.len().to_string().as_bytes());
    hex::encode(h.finalize()).to_uppercase()
}

// ---------- mock-сервер Облака Mail.ru ----------

#[derive(Clone)]
struct Node {
    is_dir: bool,
    data: Arc<Vec<u8>>,
    hash: Option<String>,
}

#[derive(Default)]
struct Ctl {
    slow: bool,
    corrupt: bool,
    delay_ms: u64,
    fail_503: u32,
}

struct MockInner {
    base: StdMutex<String>,
    nodes: HashMap<String, Node>,
    folder_cap: usize,
    ctl: StdMutex<Ctl>,
    served: AtomicU64,
    ranges: StdMutex<Vec<Option<String>>>,
    folder_calls: AtomicU64,
    dispatcher_calls: AtomicU64,
}

#[derive(Clone)]
struct St {
    inner: Arc<MockInner>,
}

struct Mock {
    inner: Arc<MockInner>,
}

#[allow(dead_code)]
impl Mock {
    fn base(&self) -> String {
        self.inner.base.lock().unwrap().clone()
    }
    fn set_slow(&self, on: bool) {
        self.inner.ctl.lock().unwrap().slow = on;
    }
    fn set_corrupt(&self, on: bool) {
        self.inner.ctl.lock().unwrap().corrupt = on;
    }
    fn set_delay_ms(&self, ms: u64) {
        self.inner.ctl.lock().unwrap().delay_ms = ms;
    }
    fn set_fail_503(&self, n: u32) {
        self.inner.ctl.lock().unwrap().fail_503 = n;
    }
    fn served(&self) -> u64 {
        self.inner.served.load(Ordering::Relaxed)
    }
    fn ranges(&self) -> Vec<Option<String>> {
        self.inner.ranges.lock().unwrap().clone()
    }
    fn folder_calls(&self) -> u64 {
        self.inner.folder_calls.load(Ordering::Relaxed)
    }
    fn dispatcher_calls(&self) -> u64 {
        self.inner.dispatcher_calls.load(Ordering::Relaxed)
    }
}

/// `entries`: (weblink, None — папка, Some(данные) — файл).
async fn start_mock(entries: Vec<(&str, Option<Vec<u8>>)>, folder_cap: usize) -> Mock {
    let mut nodes = HashMap::new();
    for (wl, data) in entries {
        match data {
            None => {
                nodes.insert(
                    wl.to_string(),
                    Node {
                        is_dir: true,
                        data: Arc::new(Vec::new()),
                        hash: None,
                    },
                );
            }
            Some(d) => {
                let hash = mrcloud_hash(&d);
                nodes.insert(
                    wl.to_string(),
                    Node {
                        is_dir: false,
                        data: Arc::new(d),
                        hash: Some(hash),
                    },
                );
            }
        }
    }
    let inner = Arc::new(MockInner {
        base: StdMutex::new(String::new()),
        nodes,
        folder_cap: folder_cap.max(1),
        ctl: StdMutex::new(Ctl::default()),
        served: AtomicU64::new(0),
        ranges: StdMutex::new(Vec::new()),
        folder_calls: AtomicU64::new(0),
        dispatcher_calls: AtomicU64::new(0),
    });
    let app = Router::new()
        .route("/api/v2/file", get(h_meta))
        .route("/api/v2/folder", get(h_folder))
        .route("/api/v2/dispatcher", get(h_dispatcher))
        .route("/get/{*path}", get(h_download))
        .with_state(St {
            inner: inner.clone(),
        });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    *inner.base.lock().unwrap() = format!("http://{addr}");
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    Mock { inner }
}

fn name_of(wl: &str) -> String {
    wl.rsplit('/').next().unwrap_or(wl).to_string()
}

async fn h_meta(State(st): State<St>, Query(q): Query<HashMap<String, String>>) -> Response {
    let wl = q.get("weblink").cloned().unwrap_or_default();
    let Some(node) = st.inner.nodes.get(&wl) else {
        return (
            StatusCode::NOT_FOUND,
            axum::Json(serde_json::json!({
                "body": {"weblink": {"value": wl, "error": "not_exists"}},
                "status": 404
            })),
        )
            .into_response();
    };
    let body = if node.is_dir {
        serde_json::json!({
            "name": name_of(&wl), "type": "folder", "kind": "folder", "weblink": wl,
            "count": {"folders": 0, "files": 0}
        })
    } else {
        serde_json::json!({
            "name": name_of(&wl), "type": "file", "kind": "file", "weblink": wl,
            "size": node.data.len(), "hash": node.hash, "mtime": 1
        })
    };
    axum::Json(serde_json::json!({"body": body, "status": 200})).into_response()
}

async fn h_folder(State(st): State<St>, Query(q): Query<HashMap<String, String>>) -> Response {
    st.inner.folder_calls.fetch_add(1, Ordering::Relaxed);
    let wl = q.get("weblink").cloned().unwrap_or_default();
    let Some(node) = st.inner.nodes.get(&wl) else {
        return (
            StatusCode::NOT_FOUND,
            axum::Json(serde_json::json!({
                "body": {"weblink": {"value": wl, "error": "not_exists"}}, "status": 404
            })),
        )
            .into_response();
    };
    if !node.is_dir {
        return (
            StatusCode::BAD_REQUEST,
            axum::Json(serde_json::json!({
                "body": {"weblink": {"value": wl, "error": "invalid"}}, "status": 400
            })),
        )
            .into_response();
    }
    let prefix = format!("{wl}/");
    let mut children: Vec<(bool, String)> = Vec::new(); // (is_dir, weblink)
    for (k, n) in st.inner.nodes.iter() {
        if let Some(rest) = k.strip_prefix(&prefix)
            && !rest.contains('/')
        {
            children.push((n.is_dir, k.clone()));
        }
    }
    children.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let folders = children.iter().filter(|c| c.0).count();
    let files = children.len() - folders;
    let offset: usize = q.get("offset").and_then(|s| s.parse().ok()).unwrap_or(0);
    let limit_req: usize = q.get("limit").and_then(|s| s.parse().ok()).unwrap_or(20);
    let limit = limit_req.min(st.inner.folder_cap).max(1);
    let end = (offset + limit).min(children.len());
    let mut list = Vec::new();
    if offset < children.len() {
        for (_, k) in &children[offset..end] {
            let n = st.inner.nodes.get(k).unwrap();
            if n.is_dir {
                list.push(serde_json::json!({
                    "name": name_of(k), "type": "folder", "kind": "folder", "weblink": k
                }));
            } else {
                list.push(serde_json::json!({
                    "name": name_of(k), "type": "file", "kind": "file", "weblink": k,
                    "size": n.data.len(), "hash": n.hash, "mtime": 1
                }));
            }
        }
    }
    axum::Json(serde_json::json!({
        "status": 200,
        "body": {
            "name": name_of(&wl), "type": "folder", "kind": "folder", "weblink": wl,
            "count": {"folders": folders, "files": files},
            "list": list
        }
    }))
    .into_response()
}

async fn h_dispatcher(State(st): State<St>) -> Response {
    st.inner.dispatcher_calls.fetch_add(1, Ordering::Relaxed);
    let base = st.inner.base.lock().unwrap().clone();
    axum::Json(serde_json::json!({
        "status": 200,
        "body": {"weblink_get": [{"count": 1, "url": format!("{base}/get")}]}
    }))
    .into_response()
}

async fn h_download(
    State(st): State<St>,
    AxPath(path): AxPath<String>,
    headers: HeaderMap,
) -> Response {
    let inner = st.inner.clone();
    let wl = path.trim_start_matches('/').to_string();
    let range = headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());

    let delay_ms;
    {
        let mut c = inner.ctl.lock().unwrap();
        inner.ranges.lock().unwrap().push(range.clone());
        if c.fail_503 > 0 {
            c.fail_503 -= 1;
            return (StatusCode::SERVICE_UNAVAILABLE, "try later").into_response();
        }
        delay_ms = c.delay_ms;
    }
    if delay_ms > 0 {
        tokio::time::sleep(Duration::from_millis(delay_ms)).await;
    }

    let Some(node) = inner.nodes.get(&wl) else {
        return (StatusCode::NOT_FOUND, "no file").into_response();
    };
    if node.is_dir {
        return (StatusCode::NOT_FOUND, "is dir").into_response();
    }
    let ctl_corrupt = inner.ctl.lock().unwrap().corrupt;
    let ctl_slow = inner.ctl.lock().unwrap().slow;

    let mut data: Vec<u8> = (*node.data).clone();
    if ctl_corrupt && !data.is_empty() {
        data[0] ^= 0xFF;
    }
    let len = data.len();
    let mut start = 0usize;
    let mut status = StatusCode::OK;
    let mut content_range: Option<String> = None;
    if let Some(rh) = range.as_deref()
        && let Some(spec) = rh.strip_prefix("bytes=")
        && let Ok(s) = spec.split('-').next().unwrap_or("").parse::<usize>()
    {
        if s >= len {
            return Response::builder()
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header(header::CONTENT_RANGE, format!("bytes */{len}"))
                .body(Body::empty())
                .unwrap();
        }
        start = s;
        status = StatusCode::PARTIAL_CONTENT;
        content_range = Some(format!("bytes {s}-{}/{}", len - 1, len));
    }
    let slice = data[start..].to_vec();
    let slice_len = slice.len() as u64;
    let mut builder = Response::builder()
        .status(status)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, slice_len.to_string());
    if let Some(cr) = content_range {
        builder = builder.header(header::CONTENT_RANGE, cr);
    }
    if ctl_slow {
        let inner2 = inner.clone();
        let stream = futures::stream::unfold((slice, 0usize), move |(d, pos)| {
            let inner3 = inner2.clone();
            async move {
                if pos >= d.len() {
                    return None;
                }
                let end = (pos + 16 * 1024).min(d.len());
                tokio::time::sleep(Duration::from_millis(20)).await;
                inner3
                    .served
                    .fetch_add((end - pos) as u64, Ordering::Relaxed);
                let bytes = bytes::Bytes::copy_from_slice(&d[pos..end]);
                Some((Ok::<_, std::io::Error>(bytes), (d, end)))
            }
        });
        builder.body(Body::from_stream(stream)).unwrap()
    } else {
        inner.served.fetch_add(slice_len, Ordering::Relaxed);
        builder.body(Body::from(slice)).unwrap()
    }
}

// ---------- хелперы тестов ----------

fn gen_data(len: usize, seed: u8) -> Vec<u8> {
    (0..len)
        .map(|i| ((i as u32 * 29 + seed as u32 * 7) % 251) as u8)
        .collect()
}

fn test_config(concurrency: usize) -> EngineConfig {
    EngineConfig {
        concurrency,
        retries: 5,
        retry_base_delay: Duration::from_millis(10),
        retry_max_delay: Duration::from_millis(40),
        ..EngineConfig::default()
    }
}

fn make_engine(
    mock: &Mock,
    dir: &std::path::Path,
    concurrency: usize,
) -> (Arc<Engine>, Arc<Store>) {
    let store = Arc::new(Store::open(dir.join("state.db")).unwrap());
    let base = format!("{}/", mock.base());
    let api = DiskClient::with_base(base.clone(), None);
    let mailru = MailRuClient::with_base(base);
    let engine = Arc::new(Engine::with_clients(
        store.clone(),
        api,
        mailru,
        test_config(concurrency),
    ));
    (engine, store)
}

async fn wait_terminal(engine: &Arc<Engine>, id: &str, timeout: Duration) -> TaskStatus {
    let t0 = std::time::Instant::now();
    loop {
        if let Some(st) = engine.status_of(id)
            && st.is_terminal()
        {
            return st;
        }
        assert!(
            t0.elapsed() < timeout,
            "таймаут задачи {id}; статус: {:?}",
            engine.status_of(id)
        );
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
}

// ---------- тесты ----------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mailru_folder_tree_with_pagination_hash_and_verify_only() {
    let a = gen_data(300_000, 1);
    let b = gen_data(200_000, 2);
    let c = b"hello world".to_vec(); // 11 байт — короткий путь хэша mrCloud
    let small = vec![7u8; 5];
    let mock = start_mock(
        vec![
            ("Ab12/Xy34", None),
            ("Ab12/Xy34/sub", None),
            ("Ab12/Xy34/empty", None),
            ("Ab12/Xy34/a.bin", Some(a.clone())),
            ("Ab12/Xy34/c.txt", Some(c.clone())),
            ("Ab12/Xy34/sub/b.bin", Some(b.clone())),
            ("Ab12/Xy34/sub/small.bin", Some(small.clone())),
        ],
        2, // страница листинга — максимум 2 элемента (в корне 4 ребёнка → 2 страницы)
    )
    .await;

    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("out");
    let (engine, _store) = make_engine(&mock, tmp.path(), 4);

    let id = engine
        .download_now(
            "https://cloud.mail.ru/public/Ab12/Xy34",
            dest.clone(),
            TaskOptions::default(),
        )
        .await
        .unwrap();
    let st = wait_terminal(&engine, &id, Duration::from_secs(20)).await;
    assert_eq!(st, TaskStatus::Completed);

    // Корень «Xy34» сохранён (preserve_root_folder по умолчанию).
    let root = dest.join("Xy34");
    assert_eq!(std::fs::read(root.join("a.bin")).unwrap(), a);
    assert_eq!(std::fs::read(root.join("c.txt")).unwrap(), c);
    assert_eq!(std::fs::read(root.join("sub/b.bin")).unwrap(), b);
    assert_eq!(std::fs::read(root.join("sub/small.bin")).unwrap(), small);
    assert!(!root.join("a.bin.part").exists());

    let task = engine.snapshot_task(&id).unwrap().unwrap();
    assert_eq!(task.total_files, 4);
    assert_eq!(task.done_files, 4);
    assert_eq!(task.total_bytes, 300_000 + 11 + 200_000 + 5);
    assert_eq!(task.done_bytes, task.total_bytes);

    let files = engine.snapshot_files(&id).unwrap();
    assert_eq!(files.len(), 4);
    assert!(files.iter().all(|f| f.status == FileStatus::Done));
    assert!(files.iter().all(|f| f.mrcloud_hash.is_some()));
    assert!(files.iter().all(|f| f.md5.is_none() && f.sha256.is_none()));
    // Пагинация: корень (4 ребёнка по 2) + sub + empty + ... ≥ 3 запросов листинга.
    assert!(
        mock.folder_calls() >= 3,
        "листинг вызван {} раз — пагинация не сработала?",
        mock.folder_calls()
    );
    // Все файлы скачаны целиком (без Range).
    assert_eq!(mock.served(), 300_000 + 11 + 200_000 + 5);

    // verify-only после порчи файла и после восстановления.
    std::fs::write(root.join("c.txt"), b"HELLO WORLD").unwrap();
    engine
        .handle(Command::VerifyOnly(id.clone()))
        .await
        .unwrap();
    let st = wait_terminal(&engine, &id, Duration::from_secs(20)).await;
    assert_eq!(st, TaskStatus::Failed);
    let files = engine.snapshot_files(&id).unwrap();
    let fc = files
        .iter()
        .find(|f| f.local_rel.ends_with("c.txt"))
        .unwrap();
    assert_eq!(fc.status, FileStatus::Failed);
    assert!(
        fc.error
            .clone()
            .unwrap_or_default()
            .contains("хэш не совпал")
    );

    std::fs::write(root.join("c.txt"), b"hello world").unwrap();
    engine
        .handle(Command::VerifyOnly(id.clone()))
        .await
        .unwrap();
    let st = wait_terminal(&engine, &id, Duration::from_secs(20)).await;
    assert_eq!(st, TaskStatus::Completed);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mailru_single_file_link_downloads() {
    let data = gen_data(100_000, 3);
    let mock = start_mock(vec![("Qq11/Ww22", Some(data.clone()))], 100).await;
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("out");
    let (engine, _store) = make_engine(&mock, tmp.path(), 2);

    let id = engine
        .download_now(
            "https://cloud.mail.ru/public/Qq11/Ww22",
            dest.clone(),
            TaskOptions::default(),
        )
        .await
        .unwrap();
    let st = wait_terminal(&engine, &id, Duration::from_secs(20)).await;
    assert_eq!(st, TaskStatus::Completed);
    assert_eq!(std::fs::read(dest.join("Ww22")).unwrap(), data);

    let files = engine.snapshot_files(&id).unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].remote_path, "Qq11/Ww22");
    assert!(files[0].mrcloud_hash.is_some());
    let ranges = mock.ranges();
    assert_eq!(ranges.len(), 1);
    assert_eq!(ranges[0], None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mailru_resume_from_part_uses_range() {
    let full = gen_data(400_000, 4);
    let mock = start_mock(vec![("Qq11/Ww22", Some(full.clone()))], 100).await;
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("out");
    std::fs::create_dir_all(&dest).unwrap();
    std::fs::write(dest.join("Ww22.part"), &full[..150_000]).unwrap();

    let (engine, _store) = make_engine(&mock, tmp.path(), 2);
    let id = engine
        .download_now(
            "https://cloud.mail.ru/public/Qq11/Ww22",
            dest.clone(),
            TaskOptions::default(),
        )
        .await
        .unwrap();
    let st = wait_terminal(&engine, &id, Duration::from_secs(20)).await;
    assert_eq!(st, TaskStatus::Completed);
    assert_eq!(std::fs::read(dest.join("Ww22")).unwrap(), full);
    assert!(!dest.join("Ww22.part").exists());

    let ranges = mock.ranges();
    assert_eq!(ranges.len(), 1);
    assert_eq!(ranges[0].as_deref(), Some("bytes=150000-"));
    assert_eq!(mock.served(), (full.len() - 150_000) as u64);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mailru_hash_mismatch_and_retry_503() {
    let data = gen_data(64_000, 5);
    let mock = start_mock(vec![("Qq11/Ww22", Some(data.clone()))], 100).await;
    mock.set_corrupt(true);
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("out");
    let (engine, _store) = make_engine(&mock, tmp.path(), 2);

    let id = engine
        .download_now(
            "https://cloud.mail.ru/public/Qq11/Ww22",
            dest.clone(),
            TaskOptions::default(),
        )
        .await
        .unwrap();
    let st = wait_terminal(&engine, &id, Duration::from_secs(20)).await;
    assert_eq!(st, TaskStatus::Failed);
    let files = engine.snapshot_files(&id).unwrap();
    assert_eq!(files[0].status, FileStatus::Failed);
    assert!(
        files[0]
            .error
            .clone()
            .unwrap_or_default()
            .contains("хэш не совпал")
    );
    assert!(!dest.join("Ww22").exists());
    assert!(!dest.join("Ww22.part").exists());

    // Порчу убираем, но первые 2 запроса дают 503 — ретраи должны довести до Done.
    mock.set_corrupt(false);
    mock.set_fail_503(2);
    let id2 = engine
        .download_now(
            "https://cloud.mail.ru/public/Qq11/Ww22",
            dest.clone(),
            TaskOptions::default(),
        )
        .await
        .unwrap();
    let st = wait_terminal(&engine, &id2, Duration::from_secs(20)).await;
    assert_eq!(st, TaskStatus::Completed);
    assert_eq!(std::fs::read(dest.join("Ww22")).unwrap(), data);
    assert!(
        mock.dispatcher_calls() >= 3,
        "на каждую попытку — свежая ссылка"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mailru_not_found_fails_without_download_attempts() {
    let mock = start_mock(vec![], 100).await;
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("out");
    let (engine, _store) = make_engine(&mock, tmp.path(), 2);

    let id = engine
        .download_now(
            "https://cloud.mail.ru/public/No00/Pe11",
            dest.clone(),
            TaskOptions::default(),
        )
        .await
        .unwrap();
    let st = wait_terminal(&engine, &id, Duration::from_secs(20)).await;
    assert_eq!(st, TaskStatus::Failed);
    let task = engine.snapshot_task(&id).unwrap().unwrap();
    let err = task.error.unwrap_or_default();
    assert!(err.contains("обход ссылки"), "ошибка: {err}");
    assert!(
        err.contains("не найден") || err.contains("not_exists"),
        "ошибка: {err}"
    );
    assert_eq!(mock.dispatcher_calls(), 0);
}
