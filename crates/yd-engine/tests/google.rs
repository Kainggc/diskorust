//! Интеграционные тесты скачивания с Google Диска через Drive API v3 на
//! локальном мок-сервере: дерево папки с пагинацией, пропуск Google-документов
//! и ярлыков, проверка MD5, докачка с Range, ошибка квоты без ретраев,
//! понятные ошибки для документов и отсутствующего API-ключа.

use axum::Router;
use axum::body::Body;
use axum::extract::{Path as AxPath, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use md5::{Digest, Md5};
use std::collections::HashMap;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;
use tokio::net::TcpListener;
use yd_api::{
    DiskClient, GOOGLE_FOLDER_MIME, GOOGLE_SHORTCUT_MIME, GoogleDriveClient, MailRuClient,
};
use yd_core::{FileStatus, Store, TaskOptions, TaskStatus};
use yd_engine::{Command, Engine, EngineConfig};

const KEY: &str = "test-google-key";

#[derive(Clone)]
struct GNode {
    id: String,
    name: String,
    mime: String,
    parent: Option<String>,
    data: Option<Vec<u8>>,
    shortcut: bool,
}

impl GNode {
    fn md5(&self) -> Option<String> {
        self.data.as_ref().map(|d| hex::encode(Md5::digest(d)))
    }
}

#[derive(Default)]
struct Ctl {
    quota_fail: bool,
    slow: bool,
    download_calls: u64,
    list_calls: u64,
    ranges: Vec<Option<String>>,
}

struct MockInner {
    nodes: HashMap<String, GNode>,
    ctl: StdMutex<Ctl>,
}

#[derive(Clone)]
struct St {
    inner: Arc<MockInner>,
}

struct Mock {
    base: String,
    inner: Arc<MockInner>,
}

impl Mock {
    fn quota_calls(&self) -> u64 {
        self.inner.ctl.lock().unwrap().download_calls
    }
    fn list_calls(&self) -> u64 {
        self.inner.ctl.lock().unwrap().list_calls
    }
    fn ranges(&self) -> Vec<Option<String>> {
        self.inner.ctl.lock().unwrap().ranges.clone()
    }
    fn set_quota_fail(&self) {
        self.inner.ctl.lock().unwrap().quota_fail = true;
    }
    fn set_slow(&self, on: bool) {
        self.inner.ctl.lock().unwrap().slow = on;
    }
}

fn file_node(id: &str, name: &str, parent: &str, data: Vec<u8>) -> GNode {
    GNode {
        id: id.into(),
        name: name.into(),
        mime: "application/octet-stream".into(),
        parent: Some(parent.into()),
        data: Some(data),
        shortcut: false,
    }
}

fn folder_node(id: &str, name: &str, parent: Option<&str>) -> GNode {
    GNode {
        id: id.into(),
        name: name.into(),
        mime: GOOGLE_FOLDER_MIME.into(),
        parent: parent.map(|s| s.to_string()),
        data: None,
        shortcut: false,
    }
}

async fn start_mock(nodes: Vec<GNode>) -> Mock {
    let mut map = HashMap::new();
    for n in nodes {
        map.insert(n.id.clone(), n);
    }
    let inner = Arc::new(MockInner {
        nodes: map,
        ctl: StdMutex::new(Ctl::default()),
    });
    let app = Router::new()
        .route("/drive/v3/files", get(h_list))
        .route("/drive/v3/files/{id}", get(h_file))
        .with_state(St {
            inner: inner.clone(),
        });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    Mock {
        base: format!("http://{addr}"),
        inner,
    }
}

fn key_ok(headers: &HeaderMap) -> bool {
    headers.get("x-goog-api-key").and_then(|v| v.to_str().ok()) == Some(KEY)
}

fn bad_key() -> Response {
    (
        StatusCode::BAD_REQUEST,
        axum::Json(serde_json::json!({
            "error": {"code": 400, "message": "API key not valid. Please pass a valid API key."}
        })),
    )
        .into_response()
}

async fn h_file(
    State(st): State<St>,
    AxPath(id): AxPath<String>,
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
    axum::extract::RawQuery(_): axum::extract::RawQuery,
) -> Response {
    if !key_ok(&headers) {
        return bad_key();
    }
    let Some(node) = st.inner.nodes.get(&id) else {
        return (
            StatusCode::NOT_FOUND,
            axum::Json(serde_json::json!({
                "error": {"code": 404, "message": "File not found."}
            })),
        )
            .into_response();
    };
    if q.get("alt").map(String::as_str) != Some("media") {
        let mut meta = serde_json::json!({
            "id": node.id,
            "name": node.name,
            "mimeType": node.mime,
        });
        if node.shortcut {
            meta["mimeType"] = serde_json::json!(GOOGLE_SHORTCUT_MIME);
            meta["shortcutDetails"] = serde_json::json!({"targetId": "target-file-id"});
        }
        if let Some(data) = &node.data {
            meta["size"] = serde_json::json!(data.len().to_string());
            meta["md5Checksum"] = serde_json::json!(node.md5().unwrap());
        }
        return axum::Json(meta).into_response();
    }
    let range = headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());
    let (quota, slow) = {
        let mut c = st.inner.ctl.lock().unwrap();
        c.download_calls += 1;
        c.ranges.push(range.clone());
        (c.quota_fail, c.slow)
    };
    if quota {
        return (
            StatusCode::FORBIDDEN,
            axum::Json(serde_json::json!({
                "error": {
                    "code": 403,
                    "message": "The download quota for this file has been exceeded.",
                    "errors": [{"reason": "downloadQuotaExceeded"}]
                }
            })),
        )
            .into_response();
    }
    let Some(data) = node.data.clone() else {
        return (StatusCode::NOT_FOUND, "folder has no media").into_response();
    };
    let len = data.len();
    let mut start = 0usize;
    let mut status = StatusCode::OK;
    let mut content_range = None;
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
        content_range = Some(format!("bytes {s}-{}/{len}", len - 1));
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
    if slow {
        let stream = futures::stream::unfold((slice, 0usize), move |(d, pos)| async move {
            if pos >= d.len() {
                return None;
            }
            let end = (pos + 16 * 1024).min(d.len());
            tokio::time::sleep(Duration::from_millis(20)).await;
            let bytes = bytes::Bytes::copy_from_slice(&d[pos..end]);
            Some((Ok::<_, std::io::Error>(bytes), (d, end)))
        });
        builder.body(Body::from_stream(stream)).unwrap()
    } else {
        builder.body(Body::from(slice)).unwrap()
    }
}

async fn h_list(
    State(st): State<St>,
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    if !key_ok(&headers) {
        return bad_key();
    }
    let query = q.get("q").cloned().unwrap_or_default();
    let folder_id = query.split('\'').nth(1).unwrap_or_default().to_string();
    {
        st.inner.ctl.lock().unwrap().list_calls += 1;
    }
    let mut children: Vec<&GNode> = st
        .inner
        .nodes
        .values()
        .filter(|n| n.parent.as_deref() == Some(folder_id.as_str()))
        .collect();
    children.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
    let page_size = q
        .get("pageSize")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(1000)
        .min(2); // маленькие страницы, чтобы проверить nextPageToken
    let offset: usize = q
        .get("pageToken")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(0);
    let end = (offset + page_size).min(children.len());
    let mut files = Vec::new();
    if offset < children.len() {
        for node in &children[offset..end] {
            let mut item = serde_json::json!({
                "id": node.id,
                "name": node.name,
                "mimeType": node.mime,
            });
            if node.shortcut {
                item["mimeType"] = serde_json::json!(GOOGLE_SHORTCUT_MIME);
                item["shortcutDetails"] = serde_json::json!({"targetId": "target-file-id"});
            }
            if let Some(data) = &node.data {
                item["size"] = serde_json::json!(data.len().to_string());
                item["md5Checksum"] = serde_json::json!(node.md5().unwrap());
            }
            files.push(item);
        }
    }
    let mut body = serde_json::json!({"files": files});
    if end < children.len() {
        body["nextPageToken"] = serde_json::json!(end.to_string());
    }
    axum::Json(body).into_response()
}

fn gen_data(len: usize, seed: u8) -> Vec<u8> {
    (0..len)
        .map(|i| ((i as u32 * 29 + seed as u32 * 7) % 251) as u8)
        .collect()
}

fn test_config(concurrency: usize) -> EngineConfig {
    EngineConfig {
        concurrency,
        retries: 4,
        retry_base_delay: Duration::from_millis(5),
        retry_max_delay: Duration::from_millis(20),
        ..EngineConfig::default()
    }
}

fn make_engine(mock: &Mock, dir: &std::path::Path, with_key: bool) -> (Arc<Engine>, Arc<Store>) {
    let store = Arc::new(Store::open(dir.join("state.db")).unwrap());
    let api = DiskClient::with_base(format!("{}/", mock.base), None);
    let mailru = MailRuClient::with_base(mock.base.clone());
    let google = GoogleDriveClient::with_base(mock.base.clone());
    if with_key {
        google.set_key(Some(KEY.into()));
    }
    let engine = Arc::new(Engine::with_providers(
        store.clone(),
        api,
        mailru,
        google,
        test_config(2),
    ));
    (engine, store)
}

async fn wait_status(
    engine: &Arc<Engine>,
    id: &str,
    want: TaskStatus,
    timeout: Duration,
) -> TaskStatus {
    let t0 = std::time::Instant::now();
    loop {
        if let Some(st) = engine.status_of(id)
            && st == want
        {
            return st;
        }
        assert!(
            t0.elapsed() < timeout,
            "таймаут ожидания {want:?} для {id}; статус: {:?}",
            engine.status_of(id)
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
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
        assert!(
            t0.elapsed() < timeout,
            "таймаут задачи {id}; статус: {:?}",
            engine.status_of(id)
        );
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
}

const ROOT: &str = "folderRoot000000000001";
const SUB: &str = "folderSub0000000000001";
const FILE_A: &str = "fileA00000000000000001";
const FILE_A2: &str = "fileA200000000000000001";
const FILE_B: &str = "fileB00000000000000001";
const FILE_DOC: &str = "fileDoc000000000000001";
const FILE_SHORTCUT: &str = "fileShortcut000000001";
const FILE_BIG: &str = "fileBig0000000000000001";

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn google_folder_tree_paginates_downloads_and_skips_docs() {
    let a = b"alpha-file".to_vec();
    let a2 = b"second-alpha".to_vec();
    let b = gen_data(50_000, 2);
    let mut nodes = vec![
        folder_node(ROOT, "Курс", None),
        folder_node(SUB, "sub", Some(ROOT)),
        file_node(FILE_A, "a.txt", ROOT, a.clone()),
        file_node(FILE_A2, "a.txt", ROOT, a2.clone()),
        file_node(FILE_B, "b.bin", SUB, b.clone()),
        GNode {
            id: FILE_DOC.into(),
            name: "Конспект".into(),
            mime: "application/vnd.google-apps.document".into(),
            parent: Some(ROOT.into()),
            data: None,
            shortcut: false,
        },
        GNode {
            id: FILE_SHORTCUT.into(),
            name: "Ярлык".into(),
            mime: GOOGLE_SHORTCUT_MIME.into(),
            parent: Some(ROOT.into()),
            data: None,
            shortcut: true,
        },
    ];
    // Всего у корня 5 детей (папка, 2 файла, документ, ярлык) — 3 страницы по 2.
    nodes.shrink_to_fit();
    let mock = start_mock(nodes).await;
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("out");
    let (engine, _store) = make_engine(&mock, tmp.path(), true);

    let id = engine
        .download_now(
            &format!("https://drive.google.com/drive/folders/{ROOT}?usp=sharing"),
            dest.clone(),
            TaskOptions::default(),
        )
        .await
        .unwrap();
    let st = wait_terminal(&engine, &id, Duration::from_secs(20)).await;
    assert_eq!(
        st,
        TaskStatus::Completed,
        "ошибка: {:?}",
        engine.snapshot_task(&id).unwrap().unwrap().error
    );

    let root = dest.join("Курс");
    assert_eq!(std::fs::read(root.join("a.txt")).unwrap(), a);
    assert_eq!(std::fs::read(root.join("a (1).txt")).unwrap(), a2);
    assert_eq!(std::fs::read(root.join("sub/b.bin")).unwrap(), b);
    assert!(!root.join("Конспект").exists());
    assert!(!root.join("Ярлык").exists());

    let task = engine.snapshot_task(&id).unwrap().unwrap();
    assert_eq!(task.title.as_deref(), Some("Курс"));
    assert_eq!(task.total_files, 3);
    assert_eq!(task.done_files, 3);
    let files = engine.snapshot_files(&id).unwrap();
    assert_eq!(files.len(), 3);
    assert!(files.iter().all(|f| f.status == FileStatus::Done));
    assert!(files.iter().all(|f| f.md5.is_some()));
    assert!(
        mock.list_calls() >= 4,
        "пагинация не сработала: {}",
        mock.list_calls()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn google_single_file_resumes_from_part_with_range() {
    let data = gen_data(1_200_000, 5);
    let mock = start_mock(vec![file_node(FILE_BIG, "big.bin", ROOT, data.clone())]).await;
    mock.set_slow(true);
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("out");
    let (engine, _store) = make_engine(&mock, tmp.path(), true);

    let id = engine
        .download_now(
            &format!("https://drive.google.com/file/d/{FILE_BIG}/view"),
            dest.clone(),
            TaskOptions::default(),
        )
        .await
        .unwrap();
    let part = dest.join("big.bin.part");
    let t0 = std::time::Instant::now();
    loop {
        if let Ok(m) = std::fs::metadata(&part)
            && m.len() >= 520_000
        {
            break;
        }
        assert!(t0.elapsed() < Duration::from_secs(10), "не дождались .part");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    engine.handle(Command::Pause(id.clone())).await.unwrap();
    wait_status(&engine, &id, TaskStatus::Paused, Duration::from_secs(10)).await;
    let paused_len = std::fs::metadata(&part).unwrap().len();
    assert!(paused_len > 0);

    mock.set_slow(false);
    engine.handle(Command::Resume(id.clone())).await.unwrap();
    let st = wait_terminal(&engine, &id, Duration::from_secs(20)).await;
    assert_eq!(
        st,
        TaskStatus::Completed,
        "ошибка: {:?}",
        engine.snapshot_task(&id).unwrap().unwrap().error
    );
    assert_eq!(std::fs::read(dest.join("big.bin")).unwrap(), data);
    assert!(
        mock.ranges().iter().any(|r| r
            .as_deref()
            .is_some_and(|s| s.starts_with(&format!("bytes={paused_len}-")))),
        "ожидался Range с {paused_len}: {:?}",
        mock.ranges()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn google_quota_error_is_clear_and_not_retried() {
    let mock = start_mock(vec![file_node(FILE_BIG, "big.bin", ROOT, vec![1, 2, 3])]).await;
    mock.set_quota_fail();
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("out");
    let (engine, _store) = make_engine(&mock, tmp.path(), true);

    let id = engine
        .download_now(
            &format!("https://drive.google.com/file/d/{FILE_BIG}/view"),
            dest,
            TaskOptions::default(),
        )
        .await
        .unwrap();
    let st = wait_terminal(&engine, &id, Duration::from_secs(15)).await;
    assert_eq!(st, TaskStatus::Failed);
    let task = engine.snapshot_task(&id).unwrap().unwrap();
    assert_eq!(task.status, TaskStatus::Failed);
    let files = engine.snapshot_files(&id).unwrap();
    let err = files[0].error.clone().unwrap_or_default();
    assert!(err.contains("квота Google"), "ошибка файла: {err}");
    assert_eq!(mock.quota_calls(), 1, "квота не должна ретраиться");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn google_native_doc_root_is_rejected_with_clear_message() {
    let mock = start_mock(vec![GNode {
        id: FILE_DOC.into(),
        name: "Документ".into(),
        mime: "application/vnd.google-apps.document".into(),
        parent: None,
        data: None,
        shortcut: false,
    }])
    .await;
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("out");
    let (engine, _store) = make_engine(&mock, tmp.path(), true);

    let id = engine
        .download_now(
            &format!("https://docs.google.com/document/d/{FILE_DOC}/edit"),
            dest,
            TaskOptions::default(),
        )
        .await
        .unwrap();
    let st = wait_terminal(&engine, &id, Duration::from_secs(15)).await;
    assert_eq!(st, TaskStatus::Failed);
    let task = engine.snapshot_task(&id).unwrap().unwrap();
    assert!(
        task.error.unwrap_or_default().contains("документы Google"),
        "ожидалось сообщение про документы Google"
    );
    assert_eq!(mock.quota_calls(), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn google_without_api_key_fails_with_hint() {
    let mock = start_mock(vec![file_node(FILE_BIG, "big.bin", ROOT, vec![1, 2, 3])]).await;
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("out");
    let (engine, _store) = make_engine(&mock, tmp.path(), false);

    let id = engine
        .download_now(
            &format!("https://drive.google.com/file/d/{FILE_BIG}/view"),
            dest,
            TaskOptions::default(),
        )
        .await
        .unwrap();
    let st = wait_terminal(&engine, &id, Duration::from_secs(15)).await;
    assert_eq!(st, TaskStatus::Failed);
    let task = engine.snapshot_task(&id).unwrap().unwrap();
    let err = task.error.unwrap_or_default();
    assert!(err.contains("не задан Google API-ключ"), "ошибка: {err}");
}
