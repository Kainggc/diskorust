//! Интеграционные тесты движка на локальном mock-сервере Яндекс.Диска:
//! рекурсия + пагинация, Range-докачка, парallelность, ретраи, хэши,
//! пауза/возобновление, verify-only, восстановление после перезапуска.

use axum::Router;
use axum::body::Body;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use md5::{Digest, Md5};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};
use tokio::net::TcpListener;
use tokio::sync::Notify;
use yd_api::DiskClient;
use yd_core::{FileStatus, Store, TaskOptions, TaskStatus};
use yd_engine::{Command, Engine, EngineConfig};

// ======================= MOCK-СЕРВЕР =======================

#[derive(Default)]
struct Control {
    /// Первые N запросов к файлу вернут 503.
    fail_503: HashMap<String, u32>,
    /// Всегда отвечать этим кодом для пути.
    always_status: HashMap<String, u16>,
    /// Портить данные (первый байт) — для проверки хэша.
    corrupt: HashSet<String>,
    /// Отдавать файл медленно, чанками по 16 КБ с задержкой.
    slow: HashSet<String>,
    /// Заморозить ответ с файлом до release_file (детерминированные тесты гонок).
    hold_files: HashMap<String, FileGate>,
    /// Задержка перед ответом (для теста параллельности).
    delay_ms: u64,
    /// Задержка ответа листинга/метаданных (для проверки обхода очереди).
    list_delay_ms: u64,
    /// Первые N выдач href будут «протухшими» (?expired=1 → 403).
    expired_hrefs: u32,
    /// Лог запросов к файлам: (путь, Range-заголовок).
    ranges: Vec<(String, Option<String>)>,
    /// Сбои листинга: ключ "папка|offset" → (сколько раз ещё вернуть код, код, Retry-After сек).
    list_fail: HashMap<String, (u32, u16, Option<u64>)>,
    /// Один раз подменить Content-Range ответа 206 (путь → заголовок).
    bad_content_range_once: HashMap<String, String>,
    /// Журнал запросов листинга: (папка, limit из запроса, offset).
    list_calls: Vec<(String, usize, usize)>,
}

#[derive(Clone)]
struct FileGate {
    notify: Arc<Notify>,
    released: Arc<AtomicBool>,
}

#[derive(Clone)]
struct Node {
    name: String,
    is_dir: bool,
    path: String,
    data: Option<Arc<Vec<u8>>>,
    md5: Option<String>,
}

type ExtraFiles = StdMutex<HashMap<String, (Node, Arc<Vec<u8>>)>>;

struct MockInner {
    root_name: String,
    root_is_file: Option<Node>,
    /// Папки: "" — корень, далее пути вида "/sub".
    folders: HashMap<String, Vec<Node>>,
    files: HashMap<String, Arc<Vec<u8>>>,
    /// Файлы, добавленные уже после старта сервера (для проверки
    /// «Проверить новые файлы»): путь → узел с данными.
    extra: ExtraFiles,
    page_cap: usize,
    ctl: StdMutex<Control>,
    served: AtomicU64,
    inflight: AtomicUsize,
    max_inflight: AtomicUsize,
    list_inflight: AtomicUsize,
    max_list_inflight: AtomicUsize,
    href_calls: AtomicU32,
    base: StdMutex<String>,
}

#[derive(Clone)]
struct MockState {
    inner: Arc<MockInner>,
}

struct MockServer {
    inner: Arc<MockInner>,
}

impl MockServer {
    fn base(&self) -> String {
        self.inner.base.lock().unwrap().clone()
    }
    fn link(&self, key: &str) -> String {
        format!("https://disk.yandex.ru/d/{key}")
    }
    fn set_fail_503(&self, path: &str, times: u32) {
        self.inner
            .ctl
            .lock()
            .unwrap()
            .fail_503
            .insert(path.into(), times);
    }
    fn set_status(&self, path: &str, code: u16) {
        self.inner
            .ctl
            .lock()
            .unwrap()
            .always_status
            .insert(path.into(), code);
    }
    fn set_corrupt(&self, path: &str, on: bool) {
        let mut c = self.inner.ctl.lock().unwrap();
        if on {
            c.corrupt.insert(path.into());
        } else {
            c.corrupt.remove(path);
        }
    }
    fn set_slow(&self, path: &str, on: bool) {
        let mut c = self.inner.ctl.lock().unwrap();
        if on {
            c.slow.insert(path.into());
        } else {
            c.slow.remove(path);
        }
    }
    fn set_delay_ms(&self, ms: u64) {
        self.inner.ctl.lock().unwrap().delay_ms = ms;
    }
    fn set_list_delay_ms(&self, ms: u64) {
        self.inner.ctl.lock().unwrap().list_delay_ms = ms;
    }
    /// Заморозить выдачу файла до `release_file` — чтобы тест точно знал,
    /// что загрузка ещё идёт, независимо от скорости машины.
    fn hold_file(&self, path: &str) {
        self.inner.ctl.lock().unwrap().hold_files.insert(
            path.into(),
            FileGate {
                notify: Arc::new(Notify::new()),
                released: Arc::new(AtomicBool::new(false)),
            },
        );
    }
    fn release_file(&self, path: &str) {
        let gate = self.inner.ctl.lock().unwrap().hold_files.get(path).cloned();
        if let Some(gate) = gate {
            gate.released.store(true, Ordering::Release);
            gate.notify.notify_one();
        }
    }
    fn set_expired_hrefs(&self, n: u32) {
        self.inner.ctl.lock().unwrap().expired_hrefs = n;
    }
    fn ranges(&self) -> Vec<(String, Option<String>)> {
        self.inner.ctl.lock().unwrap().ranges.clone()
    }
    fn clear_ranges(&self) {
        self.inner.ctl.lock().unwrap().ranges.clear();
    }
    fn served(&self) -> u64 {
        self.inner.served.load(Ordering::Relaxed)
    }
    fn max_inflight(&self) -> usize {
        self.inner.max_inflight.load(Ordering::Relaxed)
    }
    fn max_list_inflight(&self) -> usize {
        self.inner.max_list_inflight.load(Ordering::Relaxed)
    }
    fn href_calls(&self) -> u32 {
        self.inner.href_calls.load(Ordering::Relaxed)
    }
    fn set_list_fail(
        &self,
        folder: &str,
        offset: u32,
        times: u32,
        code: u16,
        retry_after: Option<u64>,
    ) {
        self.inner
            .ctl
            .lock()
            .unwrap()
            .list_fail
            .insert(format!("{folder}|{offset}"), (times, code, retry_after));
    }
    fn clear_list_fail(&self, folder: &str, offset: u32) {
        self.inner
            .ctl
            .lock()
            .unwrap()
            .list_fail
            .remove(&format!("{folder}|{offset}"));
    }
    fn set_bad_content_range_once(&self, path: &str, header: &str) {
        self.inner
            .ctl
            .lock()
            .unwrap()
            .bad_content_range_once
            .insert(path.into(), header.into());
    }
    fn list_calls(&self) -> Vec<(String, usize, usize)> {
        self.inner.ctl.lock().unwrap().list_calls.clone()
    }
    /// Добавить файл в публичную папку после старта сервера (например,
    /// «в папку залили ещё один файл»).
    fn add_file(&self, path: &str, data: Vec<u8>) {
        let mut h = Md5::new();
        h.update(&data);
        let md5 = hex::encode(h.finalize());
        let name = path.rsplit('/').next().unwrap_or(path).to_string();
        let arc = Arc::new(data);
        let node = Node {
            name,
            is_dir: false,
            path: path.to_string(),
            data: Some(arc.clone()),
            md5: Some(md5),
        };
        self.inner
            .extra
            .lock()
            .unwrap()
            .insert(path.to_string(), (node, arc));
    }
}

struct MockBuilder {
    root_name: String,
    single_file: Option<(String, Vec<u8>)>,
    files: Vec<(String, Vec<u8>)>,
    dirs: Vec<String>,
    page_cap: usize,
}

impl MockBuilder {
    fn new(root: &str) -> Self {
        Self {
            root_name: root.into(),
            single_file: None,
            files: vec![],
            dirs: vec![],
            page_cap: 1000,
        }
    }
    fn single_file(name: &str, data: Vec<u8>) -> Self {
        let mut b = Self::new(name);
        b.single_file = Some((name.to_string(), data));
        b
    }
    fn file(mut self, path: &str, data: Vec<u8>) -> Self {
        self.files.push((path.to_string(), data));
        self
    }
    fn folder(mut self, path: &str) -> Self {
        self.dirs.push(path.to_string());
        self
    }
    fn page_cap(mut self, n: usize) -> Self {
        self.page_cap = n;
        self
    }

    async fn start(self) -> MockServer {
        let md5_of = |d: &[u8]| -> String {
            let mut h = Md5::new();
            h.update(d);
            hex::encode(h.finalize())
        };
        let mut files: HashMap<String, Arc<Vec<u8>>> = HashMap::new();
        let mut md5s: HashMap<String, String> = HashMap::new();
        let mut dir_set: HashSet<String> = HashSet::new();

        let mut root_is_file = None;
        if let Some((name, data)) = &self.single_file {
            let arc = Arc::new(data.clone());
            files.insert("__root".to_string(), arc.clone());
            root_is_file = Some(Node {
                name: name.clone(),
                is_dir: false,
                path: "/".into(),
                data: Some(arc),
                md5: Some(md5_of(data)),
            });
        }

        for (path, data) in &self.files {
            let arc = Arc::new(data.clone());
            md5s.insert(path.clone(), md5_of(data));
            files.insert(path.clone(), arc);
            // все родительские папки
            let mut cur = path.clone();
            while let Some(pos) = cur.rfind('/') {
                cur.truncate(pos);
                if cur.is_empty() {
                    break;
                }
                dir_set.insert(cur.clone());
            }
        }
        for d in &self.dirs {
            dir_set.insert(d.clone());
            let mut cur = d.clone();
            while let Some(pos) = cur.rfind('/') {
                cur.truncate(pos);
                if cur.is_empty() {
                    break;
                }
                dir_set.insert(cur.clone());
            }
        }

        // Строим содержимое папок: сначала подпапки, затем файлы.
        let mut folders: HashMap<String, Vec<Node>> = HashMap::new();
        folders.insert(String::new(), vec![]);
        for d in &dir_set {
            folders.entry(d.clone()).or_default();
        }
        let mut dir_list: Vec<String> = dir_set.iter().cloned().collect();
        dir_list.sort();
        for d in &dir_list {
            let (parent, name) = match d.rfind('/') {
                Some(pos) => (d[..pos].to_string(), d[pos + 1..].to_string()),
                None => (String::new(), d.clone()),
            };
            folders.entry(parent).or_default().push(Node {
                name,
                is_dir: true,
                path: d.clone(),
                data: None,
                md5: None,
            });
        }
        for (path, arc) in &files {
            let (parent, name) = match path.rfind('/') {
                Some(pos) => (path[..pos].to_string(), path[pos + 1..].to_string()),
                None => (String::new(), path.clone()),
            };
            folders.entry(parent).or_default().push(Node {
                name,
                is_dir: false,
                path: path.clone(),
                data: Some(arc.clone()),
                md5: md5s.get(path).cloned(),
            });
        }

        let inner = Arc::new(MockInner {
            root_name: self.root_name.clone(),
            root_is_file,
            folders,
            files,
            extra: StdMutex::new(HashMap::new()),
            page_cap: self.page_cap.max(1),
            ctl: StdMutex::new(Control::default()),
            served: AtomicU64::new(0),
            inflight: AtomicUsize::new(0),
            max_inflight: AtomicUsize::new(0),
            list_inflight: AtomicUsize::new(0),
            max_list_inflight: AtomicUsize::new(0),
            href_calls: AtomicU32::new(0),
            base: StdMutex::new(String::new()),
        });
        let state = MockState {
            inner: inner.clone(),
        };

        let app = Router::new()
            .route("/v1/disk/public/resources", get(resources_handler))
            .route(
                "/v1/disk/public/resources/download",
                get(download_href_handler),
            )
            .route("/file", get(file_handler))
            .with_state(state);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        *inner.base.lock().unwrap() = format!("http://{addr}");
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        MockServer { inner }
    }
}

fn item_json(n: &Node) -> serde_json::Value {
    if n.is_dir {
        serde_json::json!({ "name": n.name, "type": "dir", "path": n.path })
    } else {
        let size = n.data.as_ref().map(|d| d.len()).unwrap_or(0);
        serde_json::json!({
            "name": n.name, "type": "file", "path": n.path, "size": size,
            "md5": n.md5, "mime_type": "application/octet-stream"
        })
    }
}

struct ListInflightGuard(Arc<MockInner>);

impl ListInflightGuard {
    fn new(inner: Arc<MockInner>) -> Self {
        let cur = inner.list_inflight.fetch_add(1, Ordering::SeqCst) + 1;
        inner.max_list_inflight.fetch_max(cur, Ordering::SeqCst);
        Self(inner)
    }
}

impl Drop for ListInflightGuard {
    fn drop(&mut self) {
        self.0.list_inflight.fetch_sub(1, Ordering::SeqCst);
    }
}

async fn resources_handler(
    State(st): State<MockState>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let inner = &st.inner;
    // Одиночный публичный файл
    if let Some(node) = &inner.root_is_file {
        return axum::Json(item_json(node)).into_response();
    }

    let folder = q
        .get("path")
        .map(|s| s.trim_end_matches('/').to_string())
        .unwrap_or_default();
    let Some(static_items) = inner.folders.get(&folder) else {
        return (
            StatusCode::NOT_FOUND,
            axum::Json(serde_json::json!({"error": "DiskNotFoundError", "description": "Ресурс не найден"})),
        )
            .into_response();
    };
    let mut items: Vec<Node> = static_items.clone();
    {
        let extra = inner.extra.lock().unwrap();
        let mut added: Vec<Node> = extra
            .iter()
            .filter(|(p, _)| {
                let parent = match p.rfind('/') {
                    Some(pos) => &p[..pos],
                    None => "",
                };
                parent == folder
            })
            .map(|(_, (node, _))| node.clone())
            .collect();
        added.sort_by(|a, b| a.name.cmp(&b.name));
        items.extend(added);
    }
    let items = &items;
    let offset: usize = q.get("offset").and_then(|s| s.parse().ok()).unwrap_or(0);
    let limit_req: usize = q.get("limit").and_then(|s| s.parse().ok()).unwrap_or(20);
    {
        let mut c = inner.ctl.lock().unwrap();
        c.list_calls.push((folder.clone(), limit_req, offset));
        let key = format!("{folder}|{offset}");
        if let Some(entry) = c.list_fail.get_mut(&key)
            && entry.0 > 0
        {
            entry.0 -= 1;
            let (code, retry_after) = (entry.1, entry.2);
            drop(c);
            let mut resp = Response::builder()
                .status(StatusCode::from_u16(code).unwrap_or(StatusCode::SERVICE_UNAVAILABLE));
            if let Some(secs) = retry_after {
                resp = resp.header(header::RETRY_AFTER, secs.to_string());
            }
            return resp.body(Body::from("try later")).unwrap();
        }
    }
    // Задержка и счётчик одновременных листингов — только для страниц
    // каталога (limit > 1): одиночные запросы метаданных (limit=1, в том
    // числе prefetch названия) не должны искажать замер.
    let list_delay_ms = inner.ctl.lock().unwrap().list_delay_ms;
    let _list_guard =
        (list_delay_ms > 0 && limit_req > 1).then(|| ListInflightGuard::new(st.inner.clone()));
    if list_delay_ms > 0 && limit_req > 1 {
        tokio::time::sleep(Duration::from_millis(list_delay_ms)).await;
    }
    let limit = limit_req.min(inner.page_cap).max(1);
    let end = (offset + limit).min(items.len());
    let slice: Vec<serde_json::Value> = if offset < items.len() {
        items[offset..end].iter().map(item_json).collect()
    } else {
        vec![]
    };
    axum::Json(serde_json::json!({
        "name": inner.root_name,
        "type": "dir",
        "path": "/",
        "_embedded": {
            "items": slice,
            "limit": limit,
            "offset": offset,
            "total": items.len(),
            "path": "/"
        }
    }))
    .into_response()
}

async fn download_href_handler(
    State(st): State<MockState>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let inner = &st.inner;
    inner.href_calls.fetch_add(1, Ordering::Relaxed);
    let p = q
        .get("path")
        .cloned()
        .unwrap_or_else(|| "__root".to_string());
    let expired = {
        let mut c = inner.ctl.lock().unwrap();
        if c.expired_hrefs > 0 {
            c.expired_hrefs -= 1;
            true
        } else {
            false
        }
    };
    let base = inner.base.lock().unwrap().clone();
    let enc: String = p
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{:02X}", b),
        })
        .collect();
    let href = if expired {
        format!("{base}/file?p={enc}&expired=1")
    } else {
        format!("{base}/file?p={enc}")
    };
    axum::Json(serde_json::json!({ "href": href, "method": "GET", "templated": false }))
        .into_response()
}

struct InflightGuard(Arc<MockInner>);
impl InflightGuard {
    fn new(inner: Arc<MockInner>) -> Self {
        let cur = inner.inflight.fetch_add(1, Ordering::SeqCst) + 1;
        inner.max_inflight.fetch_max(cur, Ordering::SeqCst);
        Self(inner)
    }
}
impl Drop for InflightGuard {
    fn drop(&mut self) {
        self.0.inflight.fetch_sub(1, Ordering::SeqCst);
    }
}

async fn file_handler(
    State(st): State<MockState>,
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let _guard = InflightGuard::new(st.inner.clone());
    let inner = st.inner.clone();
    let p = q.get("p").cloned().unwrap_or_default();
    let range_header = headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());

    let delay_ms = {
        let mut c = inner.ctl.lock().unwrap();
        c.ranges.push((p.clone(), range_header.clone()));
        if q.get("expired").map(|s| s.as_str()) == Some("1") {
            return (
                StatusCode::FORBIDDEN,
                axum::Json(serde_json::json!({"error":"Forbidden","description":"link expired"})),
            )
                .into_response();
        }
        if let Some(code) = c.always_status.get(&p).copied() {
            return (
                StatusCode::from_u16(code).unwrap_or(StatusCode::BAD_REQUEST),
                "forced status",
            )
                .into_response();
        }
        if let Some(left) = c.fail_503.get_mut(&p)
            && *left > 0
        {
            *left -= 1;
            return (StatusCode::SERVICE_UNAVAILABLE, "try later").into_response();
        }
        c.delay_ms
    };
    if delay_ms > 0 {
        tokio::time::sleep(Duration::from_millis(delay_ms)).await;
    }
    let gate = inner.ctl.lock().unwrap().hold_files.get(&p).cloned();
    if let Some(gate) = gate {
        loop {
            let notified = gate.notify.notified();
            if gate.released.load(Ordering::Acquire) {
                break;
            }
            notified.await;
        }
    }
    serve_file(&inner, &p, range_header.as_deref())
}

fn serve_file(inner: &Arc<MockInner>, p: &str, range_header: Option<&str>) -> Response {
    let Some(data) = inner
        .files
        .get(p)
        .cloned()
        .or_else(|| inner.extra.lock().unwrap().get(p).map(|(_, d)| d.clone()))
    else {
        return (StatusCode::NOT_FOUND, "no file").into_response();
    };
    let (corrupt, slow, bad_range) = {
        let mut ctl = inner.ctl.lock().unwrap();
        let corrupt = ctl.corrupt.contains(p);
        let slow = ctl.slow.contains(p);
        let bad_range = ctl.bad_content_range_once.remove(p);
        (corrupt, slow, bad_range)
    };

    let mut body_data: Vec<u8> = (*data).clone();
    if corrupt && !body_data.is_empty() {
        body_data[0] ^= 0xFF;
    }
    let len = body_data.len();
    let mut start = 0usize;
    let mut status = StatusCode::OK;
    let mut content_range: Option<String> = None;

    if let Some(rh) = range_header
        && let Some(spec) = rh.strip_prefix("bytes=")
    {
        let start_s = spec.split('-').next().unwrap_or("0");
        if let Ok(s) = start_s.parse::<usize>() {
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
            if let Some(bad) = bad_range {
                content_range = Some(bad);
            }
        }
    }

    let slice: Vec<u8> = body_data[start..].to_vec();
    let slice_len = slice.len() as u64;

    let mut builder = Response::builder()
        .status(status)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, slice_len.to_string());
    if let Some(cr) = content_range {
        builder = builder.header(header::CONTENT_RANGE, cr);
    }

    if slow {
        let inner2 = inner.clone();
        let chunk = 16 * 1024usize;
        let stream = futures::stream::unfold((slice, 0usize), move |(data, pos)| {
            let inner3 = inner2.clone();
            async move {
                if pos >= data.len() {
                    return None;
                }
                let end = (pos + chunk).min(data.len());
                tokio::time::sleep(Duration::from_millis(20)).await;
                inner3
                    .served
                    .fetch_add((end - pos) as u64, Ordering::Relaxed);
                let bytes = bytes::Bytes::copy_from_slice(&data[pos..end]);
                Some((Ok::<_, std::io::Error>(bytes), (data, end)))
            }
        });
        builder.body(Body::from_stream(stream)).unwrap()
    } else {
        inner.served.fetch_add(slice_len, Ordering::Relaxed);
        builder.body(Body::from(slice)).unwrap()
    }
}

// ======================= ХЕЛПЕРЫ ТЕСТОВ =======================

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
    mock: &MockServer,
    dir: &std::path::Path,
    concurrency: usize,
) -> (Arc<Engine>, Arc<Store>) {
    let store = Arc::new(Store::open(dir.join("state.db")).unwrap());
    let client = DiskClient::with_base(mock.base(), None);
    let engine = Arc::new(Engine::new(store.clone(), client, test_config(concurrency)));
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
        if t0.elapsed() > timeout {
            panic!(
                "таймаут ожидания терминального статуса задачи {id}; текущий: {:?}",
                engine.status_of(id)
            );
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
}

async fn wait_status(
    engine: &Arc<Engine>,
    id: &str,
    want: TaskStatus,
    timeout: Duration,
) -> TaskStatus {
    let t0 = std::time::Instant::now();
    loop {
        if let Some(st) = engine.status_of(id) {
            if st == want {
                return st;
            }
            if st.is_terminal() && st != want {
                panic!("ожидали {want:?}, получили терминальный {st:?}");
            }
        }
        if t0.elapsed() > timeout {
            panic!(
                "таймаут ожидания {want:?} для задачи {id}; сейчас: {:?}",
                engine.status_of(id)
            );
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
}

fn gen_data(len: usize, seed: u8) -> Vec<u8> {
    (0..len)
        .map(|i| ((i as u32 * 31 + seed as u32 * 7) % 251) as u8)
        .collect()
}

// ======================= ТЕСТЫ =======================

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn listing_retries_on_503_and_honors_retry_after() {
    let mock = MockBuilder::new("share")
        .file("/a.bin", gen_data(1000, 1))
        .file("/b.bin", gen_data(1000, 2))
        .file("/c.bin", gen_data(1000, 3))
        .file("/d.bin", gen_data(1000, 4))
        .file("/e.bin", gen_data(1000, 5))
        .file("/f.bin", gen_data(1000, 6))
        .page_cap(2)
        .start()
        .await;
    // Вторая страница корня (offset=2) один раз отвечает 503 с Retry-After: 1.
    mock.set_list_fail("", 2, 1, 503, Some(1));
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("out");
    let (engine, _store) = make_engine(&mock, tmp.path(), 2);

    let t0 = std::time::Instant::now();
    let id = engine
        .download_now(&mock.link("K"), dest.clone(), TaskOptions::default())
        .await
        .unwrap();
    let status = wait_terminal(&engine, &id, Duration::from_secs(20)).await;
    let elapsed = t0.elapsed();
    assert_eq!(status, TaskStatus::Completed);
    assert_eq!(engine.snapshot_files(&id).unwrap().len(), 6);
    // Пауза перед повтором взята из Retry-After (1 с), а не из backoff (10 мс).
    assert!(
        elapsed >= Duration::from_millis(900),
        "Retry-After не учтён: обход занял {elapsed:?}"
    );
    let calls = mock.list_calls();
    let page2: Vec<_> = calls
        .iter()
        .filter(|(_, limit, off)| *limit == 1000 && *off == 2)
        .collect();
    assert_eq!(
        page2.len(),
        2,
        "страница offset=2 должна быть запрошена дважды: {calls:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn scan_failure_saves_checkpoint_and_resume_continues_from_offset() {
    let data: Vec<Vec<u8>> = (0..6).map(|i| gen_data(8000, 20 + i)).collect();
    let mut b = MockBuilder::new("share").page_cap(2);
    for (i, d) in data.iter().enumerate() {
        b = b.file(&format!("/f{i}.bin"), d.clone());
    }
    let mock = b.start().await;
    // offset=2 «навсегда» (до снятия) отвечает 503: обход падает после первой страницы.
    mock.set_list_fail("", 2, 1000, 503, None);
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("out");
    let (engine, store) = make_engine(&mock, tmp.path(), 2);

    let id = engine
        .download_now(&mock.link("K"), dest.clone(), TaskOptions::default())
        .await
        .unwrap();
    let status = wait_terminal(&engine, &id, Duration::from_secs(20)).await;
    assert_eq!(status, TaskStatus::Failed);
    let task = engine.snapshot_task(&id).unwrap().unwrap();
    let err = task.error.unwrap_or_default();
    assert!(err.contains("обход ссылки"), "ошибка: {err}");
    assert!(
        store.get_scan_checkpoint(&id).unwrap().is_some(),
        "чекпоинт обхода должен сохраниться при сбое"
    );
    assert!(engine.snapshot_files(&id).unwrap_or_default().is_empty());

    // Сбой устранён, продолжаем: обход идёт с offset=2, а не с нуля.
    mock.clear_list_fail("", 2);
    let before = mock.list_calls().len();
    engine.handle(Command::Resume(id.clone())).await.unwrap();
    let status = wait_terminal(&engine, &id, Duration::from_secs(20)).await;
    assert_eq!(status, TaskStatus::Completed);
    let calls = mock.list_calls();
    let resumed = &calls[before..];
    assert_eq!(
        resumed.first(),
        Some(&(String::new(), 1000usize, 2usize)),
        "продолжение должно начаться со страницы offset=2: {resumed:?}"
    );
    assert!(
        !resumed
            .iter()
            .any(|(_, limit, off)| *limit == 1000 && *off == 0),
        "обход после продолжения начался с нуля: {resumed:?}"
    );
    assert!(store.get_scan_checkpoint(&id).unwrap().is_none());
    let files = engine.snapshot_files(&id).unwrap();
    assert_eq!(files.len(), 6);
    assert!(files.iter().all(|f| f.status == FileStatus::Done));
    for (i, d) in data.iter().enumerate() {
        assert_eq!(
            &std::fs::read(dest.join(format!("share/f{i}.bin"))).unwrap(),
            d
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn folder_tree_downloads_recursively_with_pagination_and_hash() {
    let mock = MockBuilder::new("share")
        .file("/a.bin", gen_data(300_000, 1))
        .file("/sub/b.bin", gen_data(200_000, 2))
        .file("/sub/c.txt", b"hello world".to_vec())
        .folder("/empty")
        .page_cap(2) // 4 элемента в корне → 2 страницы; в /sub — одна страница
        .start()
        .await;

    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("out");
    let (engine, _store) = make_engine(&mock, tmp.path(), 4);

    let id = engine
        .download_now(&mock.link("KEY1"), dest.clone(), TaskOptions::default())
        .await
        .unwrap();
    let status = wait_terminal(&engine, &id, Duration::from_secs(20)).await;
    assert_eq!(status, TaskStatus::Completed);

    assert_eq!(
        std::fs::read(dest.join("share/a.bin")).unwrap(),
        gen_data(300_000, 1)
    );
    assert_eq!(
        std::fs::read(dest.join("share/sub/b.bin")).unwrap(),
        gen_data(200_000, 2)
    );
    assert_eq!(
        std::fs::read(dest.join("share/sub/c.txt")).unwrap(),
        b"hello world"
    );
    assert!(!dest.join("share/a.bin.part").exists());

    let task = engine.snapshot_task(&id).unwrap().unwrap();
    assert_eq!(task.total_files, 3);
    assert_eq!(task.done_files, 3);
    assert_eq!(task.total_bytes, 300_000 + 200_000 + 11);
    assert_eq!(task.done_bytes, task.total_bytes);

    let files = engine.snapshot_files(&id).unwrap();
    assert_eq!(files.len(), 3);
    assert!(files.iter().all(|f| f.status == FileStatus::Done));
    assert!(files.iter().all(|f| f.bytes_done == f.size));

    // Ссылки на скачивание запрашивались с путями внутри публичной папки.
    let ranges = mock.ranges();
    assert!(ranges.iter().any(|(p, _)| p == "/a.bin"));
    assert!(ranges.iter().any(|(p, _)| p == "/sub/b.bin"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rescan_adds_new_files_without_redownloading_done() {
    let mock = MockBuilder::new("share")
        .file("/a.bin", gen_data(200_000, 1))
        .start()
        .await;
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("out");
    let (engine, _store) = make_engine(&mock, tmp.path(), 4);

    let id = engine
        .download_now(&mock.link("KEYR"), dest.clone(), TaskOptions::default())
        .await
        .unwrap();
    assert_eq!(
        wait_terminal(&engine, &id, Duration::from_secs(20)).await,
        TaskStatus::Completed
    );
    assert_eq!(mock.ranges().len(), 1);
    assert_eq!(mock.ranges()[0].0, "/a.bin");

    // В папку «долили» ещё два файла: один обычный, второй совпадает с
    // уже скачанным по имени без учёта регистра — должен получить суффикс.
    mock.add_file("/b.bin", gen_data(80_000, 2));
    mock.add_file("/A.BIN", gen_data(30_000, 3));

    let out = engine.rescan_download(&id).await.unwrap();
    assert_eq!(out.added_files, 2);
    assert_eq!(out.total_files, 3);
    assert_eq!(
        wait_terminal(&engine, &id, Duration::from_secs(20)).await,
        TaskStatus::Completed
    );

    let ranges = mock.ranges();
    assert_eq!(
        ranges.iter().filter(|(p, _)| p == "/a.bin").count(),
        1,
        "уже скачанный файл не должен перекачиваться"
    );
    assert!(ranges.iter().any(|(p, _)| p == "/b.bin"));
    assert!(ranges.iter().any(|(p, _)| p == "/A.BIN"));
    assert_eq!(
        std::fs::read(dest.join("share/b.bin")).unwrap(),
        gen_data(80_000, 2)
    );
    let collided = dest.join("share").join("A (1).BIN");
    assert_eq!(std::fs::read(&collided).unwrap(), gen_data(30_000, 3));

    let files = engine.snapshot_files(&id).unwrap();
    assert_eq!(files.len(), 3);
    assert!(files.iter().all(|f| f.status == FileStatus::Done));
    let task = engine.snapshot_task(&id).unwrap().unwrap();
    assert_eq!(task.total_files, 3);
    assert_eq!(task.done_files, 3);
    assert_eq!(task.total_bytes, 200_000 + 80_000 + 30_000);
    assert_eq!(task.done_bytes, task.total_bytes);

    // Повторная проверка без изменений: ничего не скачивается.
    let before = mock.ranges().len();
    let out2 = engine.rescan_download(&id).await.unwrap();
    assert_eq!(out2.added_files, 0);
    assert_eq!(out2.total_files, 3);
    assert_eq!(mock.ranges().len(), before);
    assert_eq!(
        engine.snapshot_task(&id).unwrap().unwrap().status,
        TaskStatus::Completed
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn auto_rescan_tick_runs_due_and_schedules_next() {
    let mock = MockBuilder::new("share")
        .file("/a.bin", gen_data(120_000, 11))
        .start()
        .await;
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("out");
    let (engine, store) = make_engine(&mock, tmp.path(), 2);

    let id = engine
        .download_now(&mock.link("KEYAUTO"), dest.clone(), TaskOptions::default())
        .await
        .unwrap();
    assert_eq!(
        wait_terminal(&engine, &id, Duration::from_secs(20)).await,
        TaskStatus::Completed
    );

    let enabled = engine.set_auto_rescan(&id, true, Some(5)).unwrap();
    assert!(enabled.auto_rescan_enabled);
    assert_eq!(enabled.auto_rescan_interval_minutes, 5);
    assert!(enabled.auto_rescan_next_at.is_some());

    // Интервал ещё не истёк — тик ничего не запускает.
    let now = yd_engine::engine::now_unix_secs();
    assert!(engine.auto_rescan_tick(now).unwrap().is_empty());

    // Делаем срок наступившим, добавляем новый файл и ждём автопроверку.
    let mut task = store.get_task(&id).unwrap().unwrap();
    task.auto_rescan_next_at = Some(now - 1);
    store.upsert_task(&task).unwrap();
    mock.add_file("/b.bin", gen_data(40_000, 12));

    let claimed = engine.auto_rescan_tick(now).unwrap();
    assert_eq!(claimed, vec![id.clone()]);
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    loop {
        let files = engine.snapshot_files(&id).unwrap();
        if files.len() == 2 && files.iter().all(|f| f.status == FileStatus::Done) {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "автопроверка не докачала новый файл"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(
        std::fs::read(dest.join("share/b.bin")).unwrap(),
        gen_data(40_000, 12)
    );
    let after = engine.snapshot_task(&id).unwrap().unwrap();
    assert!(after.auto_rescan_enabled);
    assert_eq!(after.auto_rescan_interval_minutes, 5);
    let next = after.auto_rescan_next_at.unwrap();
    let now_after = yd_engine::engine::now_unix_secs();
    assert!(
        next >= now_after + 270 && next <= now_after + 330,
        "интервал 5 минут с джиттером ±10%: next-now={}",
        next - now_after
    );

    // Выключение сбрасывает расписание, но сохраняет интервал.
    let off = engine.set_auto_rescan(&id, false, None).unwrap();
    assert!(!off.auto_rescan_enabled);
    assert_eq!(off.auto_rescan_interval_minutes, 5);
    assert!(off.auto_rescan_next_at.is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rescan_active_task_pauses_scans_and_resumes() {
    let mock = MockBuilder::new("share")
        .file("/a.bin", gen_data(1_000_000, 4))
        .start()
        .await;
    mock.set_slow("/a.bin", true);
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("out");
    let (engine, _store) = make_engine(&mock, tmp.path(), 1);

    let id = engine
        .download_now(&mock.link("KEYA"), dest.clone(), TaskOptions::default())
        .await
        .unwrap();
    wait_status(&engine, &id, TaskStatus::Running, Duration::from_secs(10)).await;
    mock.add_file("/b.bin", gen_data(20_000, 5));

    // Активная задача на время обхода приостанавливается и затем сама
    // продолжается; новый файл добавляется, старый докачивается с .part.
    let out = engine.rescan_download(&id).await.unwrap();
    assert_eq!(out.added_files, 1);
    assert_eq!(out.total_files, 2);
    assert_eq!(
        wait_terminal(&engine, &id, Duration::from_secs(20)).await,
        TaskStatus::Completed
    );
    assert_eq!(
        std::fs::read(dest.join("share/a.bin")).unwrap(),
        gen_data(1_000_000, 4)
    );
    assert_eq!(
        std::fs::read(dest.join("share/b.bin")).unwrap(),
        gen_data(20_000, 5)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn single_file_link_downloads_without_path_param() {
    let data = gen_data(100_000, 3);
    let mock = MockBuilder::single_file("clip.mp4", data.clone())
        .start()
        .await;
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("out");
    let (engine, _store) = make_engine(&mock, tmp.path(), 2);

    let id = engine
        .download_now(&mock.link("FILEKEY"), dest.clone(), TaskOptions::default())
        .await
        .unwrap();
    let status = wait_terminal(&engine, &id, Duration::from_secs(20)).await;
    assert_eq!(status, TaskStatus::Completed);
    assert_eq!(std::fs::read(dest.join("clip.mp4")).unwrap(), data);

    // Одиночный файл: href запрошен без параметра path (мок помечает его "__root").
    let ranges = mock.ranges();
    assert_eq!(ranges.len(), 1);
    assert_eq!(ranges[0].0, "__root");
    assert_eq!(ranges[0].1, None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn resume_from_part_uses_range_and_verifies() {
    let full = gen_data(400_000, 4);
    let mock = MockBuilder::new("share")
        .file("/big.bin", full.clone())
        .start()
        .await;
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("out");
    std::fs::create_dir_all(dest.join("share")).unwrap();
    std::fs::write(dest.join("share/big.bin.part"), &full[..150_000]).unwrap();

    let (engine, _store) = make_engine(&mock, tmp.path(), 2);
    let id = engine
        .download_now(&mock.link("K"), dest.clone(), TaskOptions::default())
        .await
        .unwrap();
    let status = wait_terminal(&engine, &id, Duration::from_secs(20)).await;
    assert_eq!(status, TaskStatus::Completed);

    assert_eq!(std::fs::read(dest.join("share/big.bin")).unwrap(), full);
    assert!(!dest.join("share/big.bin.part").exists());

    let ranges = mock.ranges();
    assert_eq!(ranges.len(), 1);
    assert_eq!(ranges[0].1.as_deref(), Some("bytes=150000-"));
    assert_eq!(mock.served(), (full.len() - 150_000) as u64);
    // Старые байты `.part` входят в прогресс, но не в среднюю скорость:
    // по сети передано только то, что докачано.
    let done = engine.snapshot_task(&id).unwrap().unwrap();
    assert_eq!(done.done_bytes, full.len() as u64);
    assert_eq!(done.active_bytes, (full.len() - 150_000) as u64);
    assert!(done.active_bytes < done.done_bytes);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pause_and_resume_continues_from_part() {
    let full = gen_data(512 * 1024, 5);
    let mock = MockBuilder::new("share")
        .file("/slow.bin", full.clone())
        .start()
        .await;
    mock.set_slow("/slow.bin", true);
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("out");
    let (engine, _store) = make_engine(&mock, tmp.path(), 2);

    let id = engine
        .download_now(&mock.link("K"), dest.clone(), TaskOptions::default())
        .await
        .unwrap();
    let wall_started = std::time::Instant::now();

    // Ждём, пока .part подрастёт
    let part = dest.join("share/slow.bin.part");
    let t0 = std::time::Instant::now();
    loop {
        let started = engine
            .snapshot_files(&id)
            .map(|fs| fs.iter().any(|f| f.bytes_done >= 48 * 1024))
            .unwrap_or(false);
        if started {
            break;
        }
        assert!(
            t0.elapsed() < Duration::from_secs(10),
            "файл не начал качаться"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    engine.handle(Command::Pause(id.clone())).await.unwrap();
    let st = wait_status(&engine, &id, TaskStatus::Paused, Duration::from_secs(10)).await;
    assert_eq!(st, TaskStatus::Paused);
    let paused_len = std::fs::metadata(&part).unwrap().len();
    assert!(paused_len > 0 && paused_len < full.len() as u64);
    assert!(!dest.join("share/slow.bin").exists());

    // Не выключаем slow: иначе докачка оставшихся ~400 КБ с локального мока
    // уложится в доли миллисекунды, active_ms не успеет вырасти и проверка
    // «активное время выросло» станет плавающей (CI уже ловил это).
    mock.clear_ranges();
    // После смены статуса рантайм удаляется из карты, а финальный снимок
    // пишется в Store чуть позже: ждём согласованный снимок, иначе можно
    // прочитать старую запись с прежним active_ms.
    let stored = {
        let t0 = std::time::Instant::now();
        loop {
            let t = engine.snapshot_task(&id).unwrap().unwrap();
            if t.status == TaskStatus::Paused {
                break t;
            }
            assert!(
                t0.elapsed() < Duration::from_secs(5),
                "снимок задачи не перешёл в Paused: {:?}",
                t.status
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    assert_eq!(stored.status, TaskStatus::Paused);
    assert_eq!(stored.done_files, 0);
    let paused_active = stored.active_ms;
    tokio::time::sleep(Duration::from_millis(350)).await;
    let still_paused = engine.snapshot_task(&id).unwrap().unwrap();
    assert_eq!(
        still_paused.active_ms, paused_active,
        "время на паузе не должно увеличивать active_ms"
    );

    engine.handle(Command::Resume(id.clone())).await.unwrap();
    let st = wait_terminal(&engine, &id, Duration::from_secs(20)).await;
    assert_eq!(st, TaskStatus::Completed);
    assert_eq!(std::fs::read(dest.join("share/slow.bin")).unwrap(), full);

    let ranges = mock.ranges();
    assert!(
        ranges
            .iter()
            .any(|(p, r)| p == "/slow.bin" && r.as_deref() == Some(&format!("bytes={paused_len}-"))),
        "ожидался Range-запрос с {paused_len} байт, получено: {ranges:?}"
    );

    let done = {
        let t0 = std::time::Instant::now();
        loop {
            let t = engine.snapshot_task(&id).unwrap().unwrap();
            if t.status == TaskStatus::Completed {
                break t;
            }
            assert!(
                t0.elapsed() < Duration::from_secs(5),
                "снимок задачи не перешёл в Completed: {:?}",
                t.status
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    assert!(
        done.active_ms > paused_active,
        "активное время должно вырасти после продолжения: paused={paused_active}, done={}, wall={}",
        done.active_ms,
        wall_started.elapsed().as_millis()
    );
    assert!(
        done.active_ms < wall_started.elapsed().as_millis() as u64,
        "пауза не должна входить в active_ms"
    );
    match done.average_speed_bps() {
        Some(bps) => assert!(bps > 0.0, "средняя скорость должна быть положительной"),
        None => assert!(
            done.active_ms < yd_core::AVERAGE_SPEED_MIN_ACTIVE_MS
                || done.active_bytes < yd_core::AVERAGE_SPEED_MIN_BYTES,
            "средней нет только до порога показа ({} мс, {} байт)",
            done.active_ms,
            done.active_bytes
        ),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrency_limits_parallel_downloads() {
    let mut b = MockBuilder::new("share");
    for i in 0..12 {
        b = b.file(&format!("/f{i:02}.bin"), gen_data(20_000, i as u8));
    }
    let mock = b.start().await;
    mock.set_delay_ms(60);
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("out");
    let (engine, _store) = make_engine(&mock, tmp.path(), 4);

    let id = engine
        .download_now(&mock.link("K"), dest.clone(), TaskOptions::default())
        .await
        .unwrap();
    let status = wait_terminal(&engine, &id, Duration::from_secs(20)).await;
    assert_eq!(status, TaskStatus::Completed);

    let max = mock.max_inflight();
    assert!(max <= 4, "одновременных запросов больше лимита: {max}");
    assert!(max >= 2, "запросы не шли параллельно: max={max}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn retries_on_503_and_expired_href() {
    let data = gen_data(32_000, 6);
    let mock = MockBuilder::new("share")
        .file("/flaky.bin", data.clone())
        .start()
        .await;
    mock.set_fail_503("/flaky.bin", 2);
    mock.set_expired_hrefs(1);

    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("out");
    let (engine, _store) = make_engine(&mock, tmp.path(), 2);

    let id = engine
        .download_now(&mock.link("K"), dest.clone(), TaskOptions::default())
        .await
        .unwrap();
    let status = wait_terminal(&engine, &id, Duration::from_secs(20)).await;
    assert_eq!(status, TaskStatus::Completed);
    assert_eq!(std::fs::read(dest.join("share/flaky.bin")).unwrap(), data);

    // 4 попытки: протухший href (403), 503, 503, 200 → минимум 4 выдачи href.
    assert!(
        mock.href_calls() >= 4,
        "href запрашивался {} раз",
        mock.href_calls()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hash_mismatch_fails_file_and_task() {
    let mock = MockBuilder::new("share")
        .file("/bad.bin", gen_data(64_000, 7))
        .start()
        .await;
    mock.set_corrupt("/bad.bin", true);
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("out");
    let (engine, _store) = make_engine(&mock, tmp.path(), 2);

    let id = engine
        .download_now(&mock.link("K"), dest.clone(), TaskOptions::default())
        .await
        .unwrap();
    let status = wait_terminal(&engine, &id, Duration::from_secs(20)).await;
    assert_eq!(status, TaskStatus::Failed);

    let task = engine.snapshot_task(&id).unwrap().unwrap();
    assert!(
        task.error
            .unwrap_or_default()
            .contains("не скачано файлов: 1")
    );

    let files = engine.snapshot_files(&id).unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].status, FileStatus::Failed);
    let err = files[0].error.clone().unwrap_or_default();
    assert!(err.contains("хэш не совпал"), "ошибка: {err}");

    assert!(!dest.join("share/bad.bin").exists());
    assert!(!dest.join("share/bad.bin.part").exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn verify_only_detects_mismatch_and_missing() {
    let a = gen_data(50_000, 8);
    let b = gen_data(30_000, 9);
    let mock = MockBuilder::new("share")
        .file("/a.bin", a.clone())
        .file("/sub/b.bin", b.clone())
        .start()
        .await;
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("out");
    let (engine, _store) = make_engine(&mock, tmp.path(), 2);

    let id = engine
        .download_now(&mock.link("K"), dest.clone(), TaskOptions::default())
        .await
        .unwrap();
    assert_eq!(
        wait_terminal(&engine, &id, Duration::from_secs(20)).await,
        TaskStatus::Completed
    );

    // Портим один файл и удаляем другой
    let mut bad = a.clone();
    bad[10] ^= 0xFF;
    std::fs::write(dest.join("share/a.bin"), &bad).unwrap();
    std::fs::remove_file(dest.join("share/sub/b.bin")).unwrap();

    engine
        .handle(Command::VerifyOnly(id.clone()))
        .await
        .unwrap();
    let status = wait_terminal(&engine, &id, Duration::from_secs(20)).await;
    assert_eq!(status, TaskStatus::Failed);

    let files = engine.snapshot_files(&id).unwrap();
    let fa = files
        .iter()
        .find(|f| f.local_rel.ends_with("a.bin"))
        .unwrap();
    let fb = files
        .iter()
        .find(|f| f.local_rel.ends_with("b.bin"))
        .unwrap();
    assert_eq!(fa.status, FileStatus::Failed);
    assert!(
        fa.error
            .clone()
            .unwrap_or_default()
            .contains("хэш не совпал")
    );
    assert_eq!(fb.status, FileStatus::Failed);
    assert!(fb.error.clone().unwrap_or_default().contains("отсутствует"));
    let task = engine.snapshot_task(&id).unwrap().unwrap();
    let err = task.error.unwrap_or_default();
    assert!(err.contains("не совпало хэшей — 1"), "ошибка: {err}");
    assert!(err.contains("отсутствует файлов — 1"), "ошибка: {err}");

    // Чиним файлы и проверяем снова
    std::fs::write(dest.join("share/a.bin"), &a).unwrap();
    std::fs::write(dest.join("share/sub/b.bin"), &b).unwrap();
    engine
        .handle(Command::VerifyOnly(id.clone()))
        .await
        .unwrap();
    let status = wait_terminal(&engine, &id, Duration::from_secs(20)).await;
    assert_eq!(status, TaskStatus::Completed);
    let files = engine.snapshot_files(&id).unwrap();
    assert!(files.iter().all(|f| f.status == FileStatus::Done));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn recover_on_startup_marks_active_paused_and_resumes_from_part() {
    let full = gen_data(300_000, 10);
    let mock = MockBuilder::new("share")
        .file("/big.bin", full.clone())
        .start()
        .await;

    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("out");
    std::fs::create_dir_all(dest.join("share")).unwrap();
    // «Аварийно прерванная» загрузка: .part на 100 КБ и задача в статусе Running.
    std::fs::write(dest.join("share/big.bin.part"), &full[..100_000]).unwrap();

    let (engine, store) = make_engine(&mock, tmp.path(), 2);

    // Готовим состояние в базе: задача Running + файл Downloading.
    let task_id = "crashed-task".to_string();
    {
        use yd_core::{FileEntry, Task, TaskKind, TaskSource};
        let md5 = {
            let mut h = Md5::new();
            h.update(&full);
            hex::encode(h.finalize())
        };
        let now = yd_engine::engine::now_ms();
        let task = Task {
            id: task_id.clone(),
            kind: TaskKind::Download,
            status: TaskStatus::Running,
            source: TaskSource::PublicLink {
                url: "https://disk.yandex.ru/d/K".into(),
                public_key: "K".into(),
            },
            title: None,
            dest_dir: dest.clone(),
            total_files: 1,
            done_files: 0,
            total_bytes: full.len() as u64,
            done_bytes: 100_000,
            skipped_files: 0,
            skipped_bytes: 0,
            error: None,
            created_at: now,
            updated_at: now,
            options: TaskOptions::default(),
            auto_rescan_enabled: false,
            auto_rescan_interval_minutes: yd_core::AUTO_RESCAN_DEFAULT_MINUTES,
            auto_rescan_next_at: None,
            active_ms: 0,
            active_bytes: 0,
        };
        store.upsert_task(&task).unwrap();
        let entry = FileEntry {
            task_id: task_id.clone(),
            idx: 0,
            remote_path: "/big.bin".into(),
            local_rel: "share/big.bin".into(),
            size: full.len() as u64,
            md5: Some(md5),
            sha256: None,
            mrcloud_hash: None,
            local_mtime_ms: None,
            status: FileStatus::Downloading,
            bytes_done: 90_000,
            error: None,
        };
        store.upsert_files(&[entry]).unwrap();
    }

    let recovered = engine.recover_on_startup().unwrap();
    assert_eq!(recovered, 1);

    let task = store.get_task(&task_id).unwrap().unwrap();
    assert_eq!(task.status, TaskStatus::Paused);
    let files = store.list_files(&task_id).unwrap();
    assert_eq!(files[0].status, FileStatus::Paused);

    engine
        .handle(Command::Resume(task_id.clone()))
        .await
        .unwrap();
    let st = wait_terminal(&engine, &task_id, Duration::from_secs(20)).await;
    assert_eq!(st, TaskStatus::Completed);
    assert_eq!(std::fs::read(dest.join("share/big.bin")).unwrap(), full);

    // Докачка пошла с фактического размера .part (100 000), а не с сохранённых 90 000.
    let ranges = mock.ranges();
    assert_eq!(ranges[0].1.as_deref(), Some("bytes=100000-"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn recover_on_startup_marks_queued_tasks_paused_and_resume_starts_them() {
    use yd_core::{Task, TaskKind, TaskSource};
    let data = gen_data(16_000, 12);
    let mock = MockBuilder::new("share")
        .file("/queued.bin", data.clone())
        .start()
        .await;
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("out");
    let (engine, store) = make_engine(&mock, tmp.path(), 2);
    let task_id = "queued-task".to_string();
    let now = yd_engine::engine::now_ms();
    store
        .upsert_task(&Task {
            id: task_id.clone(),
            kind: TaskKind::Download,
            status: TaskStatus::Queued,
            source: TaskSource::PublicLink {
                url: "https://disk.yandex.ru/d/K".into(),
                public_key: "K".into(),
            },
            title: None,
            dest_dir: dest.clone(),
            total_files: 0,
            done_files: 0,
            total_bytes: 0,
            done_bytes: 0,
            skipped_files: 0,
            skipped_bytes: 0,
            error: None,
            created_at: now,
            updated_at: now,
            options: TaskOptions::default(),
            auto_rescan_enabled: false,
            auto_rescan_interval_minutes: yd_core::AUTO_RESCAN_DEFAULT_MINUTES,
            auto_rescan_next_at: None,
            active_ms: 0,
            active_bytes: 0,
        })
        .unwrap();

    // После перезапуска задача из очереди не должна оставаться в Queued навсегда.
    assert_eq!(engine.recover_on_startup().unwrap(), 1);
    assert_eq!(
        store.get_task(&task_id).unwrap().unwrap().status,
        TaskStatus::Paused
    );
    // «Продолжить» после восстановления реально запускает её.
    engine
        .handle(Command::Resume(task_id.clone()))
        .await
        .unwrap();
    assert_eq!(
        wait_terminal(&engine, &task_id, Duration::from_secs(20)).await,
        TaskStatus::Completed
    );
    assert_eq!(std::fs::read(dest.join("share/queued.bin")).unwrap(), data);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancel_without_keep_part_removes_part_file() {
    let full = gen_data(512 * 1024, 11);
    let mock = MockBuilder::new("share")
        .file("/slow.bin", full.clone())
        .start()
        .await;
    mock.set_slow("/slow.bin", true);
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("out");
    let (engine, _store) = make_engine(&mock, tmp.path(), 2);

    let opts = TaskOptions {
        keep_part_on_cancel: false,
        ..TaskOptions::default()
    };
    let id = engine
        .download_now(&mock.link("K"), dest.clone(), opts)
        .await
        .unwrap();

    let part = dest.join("share/slow.bin.part");
    let t0 = std::time::Instant::now();
    loop {
        let started = engine
            .snapshot_files(&id)
            .map(|fs| fs.iter().any(|f| f.bytes_done >= 32 * 1024))
            .unwrap_or(false);
        if started {
            break;
        }
        assert!(
            t0.elapsed() < Duration::from_secs(10),
            "файл не начал качаться"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    engine.handle(Command::Cancel(id.clone())).await.unwrap();
    let st = wait_terminal(&engine, &id, Duration::from_secs(10)).await;
    assert_eq!(st, TaskStatus::Canceled);
    assert!(
        !part.exists(),
        ".part должен быть удалён при keep_part_on_cancel = false"
    );
    assert!(!dest.join("share/slow.bin").exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn remove_task_deletes_records_and_stops_download() {
    let full = gen_data(512 * 1024, 12);
    let mock = MockBuilder::new("share")
        .file("/slow.bin", full.clone())
        .start()
        .await;
    mock.set_slow("/slow.bin", true);
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("out");
    let (engine, store) = make_engine(&mock, tmp.path(), 2);

    let id = engine
        .download_now(&mock.link("K"), dest.clone(), TaskOptions::default())
        .await
        .unwrap();
    let t0 = std::time::Instant::now();
    loop {
        let started = engine
            .snapshot_files(&id)
            .map(|fs| fs.iter().any(|f| f.bytes_done >= 32 * 1024))
            .unwrap_or(false);
        if started {
            break;
        }
        assert!(
            t0.elapsed() < Duration::from_secs(10),
            "файл не начал качаться"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    engine.handle(Command::Remove(id.clone())).await.unwrap();
    assert!(store.get_task(&id).unwrap().is_none());
    assert!(store.list_files(&id).unwrap().is_empty());

    // Даём координатору время завершиться — запись не должна воскреснуть.
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(
        store.get_task(&id).unwrap().is_none(),
        "удалённая задача вернулась в базу"
    );
    assert!(engine.status_of(&id).is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn remove_with_files_deletes_download_files_and_rejects_upload() {
    let mock = MockBuilder::new("share")
        .file("/a.bin", gen_data(300_000, 1))
        .file("/sub/b.bin", gen_data(200_000, 2))
        .start()
        .await;
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("out");
    let (engine, store) = make_engine(&mock, tmp.path(), 4);
    let id = engine
        .download_now(&mock.link("KEY1"), dest.clone(), TaskOptions::default())
        .await
        .unwrap();
    assert_eq!(
        wait_terminal(&engine, &id, Duration::from_secs(20)).await,
        TaskStatus::Completed
    );
    let a = dest.join("share/a.bin");
    let b = dest.join("share/sub/b.bin");
    assert!(a.exists() && b.exists());
    // Файл пользователя в той же папке задачи не должен пострадать.
    std::fs::write(dest.join("share/keep.txt"), b"keep").unwrap();

    let deleted = engine.remove_with_files(&id).await.unwrap();
    assert_eq!(deleted, 2);
    assert!(!a.exists(), "готовый файл задачи не удалён");
    assert!(!b.exists(), "файл из подпапки задачи не удалён");
    assert!(
        !dest.join("share/sub").exists(),
        "пустая подпапка задачи осталась"
    );
    assert!(dest.join("share/keep.txt").exists(), "чужой файл удалён");
    assert!(store.get_task(&id).unwrap().is_none());
    assert!(store.list_files(&id).unwrap().is_empty());

    // Тест: файлы со статусом Skipped не удаляются, даже если по их пути
    // лежит файл пользователя.
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("out");
    let (engine, store) = make_engine(&mock, tmp.path(), 4);
    let id = engine
        .download_now(&mock.link("KEY1"), dest.clone(), TaskOptions::default())
        .await
        .unwrap();
    assert_eq!(
        wait_terminal(&engine, &id, Duration::from_secs(20)).await,
        TaskStatus::Completed
    );
    let b = dest.join("share/sub/b.bin");
    let mut files = store.list_files(&id).unwrap();
    for f in &mut files {
        if f.local_rel.ends_with("b.bin") {
            f.status = FileStatus::Skipped;
        }
    }
    store.upsert_files(&files).unwrap();
    std::fs::write(&b, b"user-file").unwrap();
    let deleted = engine.remove_with_files(&id).await.unwrap();
    assert_eq!(deleted, 1);
    assert!(!dest.join("share/a.bin").exists());
    assert_eq!(
        std::fs::read(&b).unwrap(),
        b"user-file",
        "файл по пути Skipped не должен удаляться"
    );

    // Выгрузка: удалять исходные локальные файлы нельзя.
    let src = tmp.path().join("upload-source.txt");
    std::fs::write(&src, b"source").unwrap();
    let up = engine
        .create_upload_task(vec![src.clone()], "/", TaskOptions::default())
        .unwrap();
    let err = engine.remove_with_files(&up).await.unwrap_err();
    assert!(err.to_string().contains("только задачу скачивания"));
    assert!(src.exists(), "исходный файл выгрузки удалён");
    assert!(store.get_task(&up).unwrap().is_some());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn non_retryable_404_fails_file_without_retries() {
    let mock = MockBuilder::new("share")
        .file("/missing.bin", gen_data(1000, 13))
        .start()
        .await;
    mock.clear_ranges();
    mock.set_status("/missing.bin", 404);
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("out");
    let (engine, _store) = make_engine(&mock, tmp.path(), 1);

    let id = engine
        .download_now(&mock.link("K"), dest.clone(), TaskOptions::default())
        .await
        .unwrap();
    let st = wait_terminal(&engine, &id, Duration::from_secs(10)).await;
    assert_eq!(st, TaskStatus::Failed);
    let files = engine.snapshot_files(&id).unwrap();
    assert_eq!(files[0].status, FileStatus::Failed);
    assert!(files[0].error.clone().unwrap_or_default().contains("404"));
    assert_eq!(mock.ranges().len(), 1, "404 не должен ретраиться");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn many_files_download_fast_and_persist() {
    let mut b = MockBuilder::new("big");
    for i in 0..1500 {
        b = b.file(
            &format!("/dir{}/f{i:04}.bin", i % 15),
            gen_data(2048, (i % 200) as u8),
        );
    }
    let mock = b.page_cap(500).start().await;
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("out");
    let (engine, store) = make_engine(&mock, tmp.path(), 32);

    let t0 = Instant::now();
    let id = engine
        .download_now(&mock.link("K"), dest.clone(), TaskOptions::default())
        .await
        .unwrap();
    let st = wait_terminal(&engine, &id, Duration::from_secs(60)).await;
    let elapsed = t0.elapsed();
    assert_eq!(st, TaskStatus::Completed);
    let files = store.list_files(&id).unwrap();
    assert_eq!(files.len(), 1500);
    assert!(
        files
            .iter()
            .all(|f| f.status == FileStatus::Done && f.bytes_done == f.size)
    );
    let task = store.get_task(&id).unwrap().unwrap();
    assert_eq!(task.total_files, 1500);
    assert_eq!(task.done_files, 1500);
    assert_eq!(task.done_bytes, 1500 * 2048);
    eprintln!(
        "many_files: 1500 файлов за {elapsed:?}, пик параллельности {}",
        mock.max_inflight()
    );
    assert!(
        elapsed < Duration::from_secs(30),
        "слишком медленно: {elapsed:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn skip_file_then_enable_back_after_completion() {
    let a = gen_data(256 * 1024, 11);
    let b = gen_data(128 * 1024, 12);
    let c = gen_data(64 * 1024, 13);
    let mock = MockBuilder::new("share")
        .file("/a.bin", a.clone())
        .file("/b.bin", b.clone())
        .file("/c.bin", c.clone())
        .start()
        .await;
    mock.set_slow("/a.bin", true);
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("out");
    let (engine, _store) = make_engine(&mock, tmp.path(), 1);
    let id = engine
        .download_now(&mock.link("K"), dest.clone(), TaskOptions::default())
        .await
        .unwrap();

    // Ждём список файлов и старт a.bin (самый крупный идёт первым).
    let t0 = std::time::Instant::now();
    let idx_b = loop {
        let files = engine.snapshot_files(&id).unwrap_or_default();
        if let Some(fb) = files.iter().find(|f| f.remote_path.ends_with("/b.bin"))
            && files
                .iter()
                .any(|f| f.remote_path.ends_with("/a.bin") && f.bytes_done > 0)
        {
            break fb.idx;
        }
        assert!(
            t0.elapsed() < Duration::from_secs(10),
            "список файлов/старт не появились"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    };

    // Отмечаем b.bin «не скачивать» прямо во время загрузки задачи.
    engine.set_files_skipped(&id, &[idx_b], true).unwrap();
    let st = wait_terminal(&engine, &id, Duration::from_secs(20)).await;
    assert_eq!(st, TaskStatus::Completed);
    assert!(dest.join("share/a.bin").exists());
    assert!(dest.join("share/c.bin").exists());
    assert!(
        !dest.join("share/b.bin").exists(),
        "пропущенный файл не скачан"
    );
    let task = engine.snapshot_task(&id).unwrap().unwrap();
    assert_eq!(task.total_files, 2);
    assert_eq!(task.done_files, 2);
    assert_eq!(task.total_bytes, a.len() as u64 + c.len() as u64);
    assert_eq!(task.done_bytes, task.total_bytes);
    // Счётчики пропущенного (для панели «Скачивать: …» в GUI и флагов меню).
    assert_eq!(task.skipped_files, 1);
    assert_eq!(task.skipped_bytes, b.len() as u64);

    // Возвращаем файл (задача завершена) и докачиваем.
    engine.set_files_skipped(&id, &[idx_b], false).unwrap();
    let files = engine.snapshot_files(&id).unwrap();
    let fb = files.iter().find(|f| f.idx == idx_b).unwrap();
    assert_eq!(fb.status, FileStatus::Pending);
    let task = engine.snapshot_task(&id).unwrap().unwrap();
    assert_eq!(task.total_files, 3);
    assert_eq!(task.total_bytes, (a.len() + b.len() + c.len()) as u64);
    assert_eq!(task.skipped_files, 0);
    assert_eq!(task.skipped_bytes, 0);

    mock.set_slow("/a.bin", false);
    engine.handle(Command::Resume(id.clone())).await.unwrap();
    let st = wait_terminal(&engine, &id, Duration::from_secs(20)).await;
    assert_eq!(st, TaskStatus::Completed);
    assert_eq!(std::fs::read(dest.join("share/b.bin")).unwrap(), b);
    let task = engine.snapshot_task(&id).unwrap().unwrap();
    assert_eq!(task.done_files, 3);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn global_transfer_limit_shared_across_tasks() {
    let mut b = MockBuilder::new("share");
    for i in 0..6 {
        b = b.file(&format!("/g{i}.bin"), gen_data(16_000, 30 + i));
    }
    let mock = b.start().await;
    mock.set_delay_ms(70);
    let tmp = tempfile::tempdir().unwrap();
    // Общий лимит 3, хотя у каждой задачи свой пул по 4 воркера.
    let (engine, _store) = make_engine(&mock, tmp.path(), 3);
    let opts = TaskOptions {
        concurrency: Some(4),
        ..Default::default()
    };
    let d1 = tmp.path().join("out1");
    let d2 = tmp.path().join("out2");
    let id1 = engine
        .download_now(&mock.link("K"), d1.clone(), opts.clone())
        .await
        .unwrap();
    let id2 = engine
        .download_now(&mock.link("K"), d2.clone(), opts)
        .await
        .unwrap();
    assert_eq!(
        wait_terminal(&engine, &id1, Duration::from_secs(20)).await,
        TaskStatus::Completed
    );
    assert_eq!(
        wait_terminal(&engine, &id2, Duration::from_secs(20)).await,
        TaskStatus::Completed
    );
    let max = mock.max_inflight();
    assert!(max <= 3, "общий лимит передач превышен: {max}");
    assert!(max >= 2, "запросы не шли параллельно: max={max}");
    for d in [&d1, &d2] {
        for i in 0..6 {
            assert!(d.join(format!("share/g{i}.bin")).is_file());
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn queued_scans_are_limited_concurrently() {
    let mock = MockBuilder::new("share")
        .file("/a.bin", gen_data(64_000, 63))
        .start()
        .await;
    mock.set_list_delay_ms(300);
    let tmp = tempfile::tempdir().unwrap();
    let (engine, _store) = make_engine(&mock, tmp.path(), 2);
    engine.set_max_active_tasks(1);
    let opts = TaskOptions {
        concurrency: Some(1),
        ..Default::default()
    };
    let mut ids = Vec::new();
    for n in 0..5 {
        let id = engine
            .download_now(
                &mock.link("K"),
                tmp.path().join(format!("out{n}")),
                opts.clone(),
            )
            .await
            .unwrap();
        ids.push(id);
    }
    for id in &ids {
        assert_eq!(
            wait_terminal(&engine, id, Duration::from_secs(15)).await,
            TaskStatus::Completed,
            "задача {id} не завершилась"
        );
    }
    let max = mock.max_list_inflight();
    assert!(
        max <= yd_engine::MAX_CONCURRENT_SCANS,
        "одновременных обходов больше лимита {}: {max}",
        yd_engine::MAX_CONCURRENT_SCANS
    );
    assert!(
        max >= 2,
        "обходы не шли параллельно в пределах лимита: max={max}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn task_promoted_during_scan_switches_status_to_scanning() {
    let mock = MockBuilder::new("share")
        .file("/a.bin", gen_data(64_000, 62))
        .start()
        .await;
    mock.set_list_delay_ms(800);
    mock.hold_file("/a.bin");
    let tmp = tempfile::tempdir().unwrap();
    let (engine, _store) = make_engine(&mock, tmp.path(), 2);
    engine.set_max_active_tasks(1);
    let opts = TaskOptions {
        concurrency: Some(1),
        ..Default::default()
    };
    let id1 = engine
        .download_now(&mock.link("K"), tmp.path().join("out1"), opts.clone())
        .await
        .unwrap();
    wait_status(&engine, &id1, TaskStatus::Running, Duration::from_secs(5)).await;

    let id2 = engine
        .download_now(&mock.link("K"), tmp.path().join("out2"), opts)
        .await
        .unwrap();
    // Вторая задача в очереди и уже обходит ссылку (листинг задержан).
    let t0 = std::time::Instant::now();
    loop {
        if mock
            .list_calls()
            .iter()
            .filter(|(_, limit, _)| *limit > 1)
            .count()
            >= 2
        {
            break;
        }
        if t0.elapsed() > Duration::from_secs(5) {
            panic!("обход второй задачи не начался: {:?}", mock.list_calls());
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(engine.status_of(&id2), Some(TaskStatus::Queued));

    // Отпускаем первую задачу: она быстро докачивает файл и освобождает слот,
    // пока вторая ещё спит в задержанном листинге.
    mock.release_file("/a.bin");
    assert_eq!(
        wait_terminal(&engine, &id1, Duration::from_secs(5)).await,
        TaskStatus::Completed
    );
    let t0 = std::time::Instant::now();
    let mut saw_scanning = false;
    while t0.elapsed() < Duration::from_millis(400) {
        if engine.status_of(&id2) == Some(TaskStatus::Scanning) {
            saw_scanning = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(
        saw_scanning,
        "задача, получившая слот во время обхода, должна перейти в Scanning: {:?}",
        engine.status_of(&id2)
    );
    assert_eq!(
        wait_terminal(&engine, &id2, Duration::from_secs(5)).await,
        TaskStatus::Completed
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn remove_queued_task_during_scan_leaves_no_ghost() {
    let mock = MockBuilder::new("share")
        .file("/a.bin", gen_data(64_000, 61))
        .start()
        .await;
    mock.set_list_delay_ms(250);
    mock.set_slow("/a.bin", true);
    let tmp = tempfile::tempdir().unwrap();
    let (engine, store) = make_engine(&mock, tmp.path(), 2);
    engine.set_max_active_tasks(1);
    let opts = TaskOptions {
        concurrency: Some(1),
        ..Default::default()
    };
    let id1 = engine
        .download_now(&mock.link("K"), tmp.path().join("out1"), opts.clone())
        .await
        .unwrap();
    let id2 = engine
        .download_now(&mock.link("K"), tmp.path().join("out2"), opts)
        .await
        .unwrap();

    // Ждём, пока оба обхода реально начнут листинг: вторая задача стоит в
    // очереди, но её обход уже идёт.
    let t0 = std::time::Instant::now();
    loop {
        if mock
            .list_calls()
            .iter()
            .filter(|(_, limit, _)| *limit > 1)
            .count()
            >= 2
        {
            break;
        }
        if t0.elapsed() > Duration::from_secs(5) {
            panic!("обходы не начались: {:?}", mock.list_calls());
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(engine.status_of(&id2), Some(TaskStatus::Queued));
    assert!(mock.max_list_inflight() >= 1);

    engine
        .handle(Command::Remove(id2.clone()))
        .await
        .expect("удаление задачи в очереди");
    assert!(store.get_task(&id2).unwrap().is_none());

    // Даём задержанному листингу завершиться: обход не должен вернуть
    // удалённую задачу и её файлы в Store.
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(
        store.get_task(&id2).unwrap().is_none(),
        "удалённая задача воскресла в Store после обхода"
    );
    assert!(
        store.list_files(&id2).unwrap().is_empty(),
        "у удалённой задачи остались файлы в Store"
    );
    assert!(engine.snapshot_task(&id2).unwrap().is_none());
    assert_eq!(engine.queue_position(&id2), None);
    engine.handle(Command::Remove(id1)).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn task_queue_limits_active_tasks() {
    let mut b = MockBuilder::new("share");
    for i in 0..4 {
        b = b.file(&format!("/q{i}.bin"), gen_data(16_000, 40 + i));
    }
    let mock = b.start().await;
    mock.set_delay_ms(100);
    let tmp = tempfile::tempdir().unwrap();
    let (engine, store) = make_engine(&mock, tmp.path(), 4);
    // По одному воркеру на задачу: первая занимает слот ~4×100 мс, вторая столько же.
    let opts = TaskOptions {
        concurrency: Some(1),
        ..Default::default()
    };
    let mut ids = Vec::new();
    for n in 0..3 {
        let dest = tmp.path().join(format!("out{n}"));
        let id = engine
            .download_now(&mock.link("K"), dest, opts.clone())
            .await
            .unwrap();
        ids.push(id);
    }
    // Пока две первые задачи работают, третья ждёт в очереди, но обход
    // ссылки уже выполняется: название, размер и список файлов должны
    // появиться до получения слота, а статус остаётся Queued.
    let t0 = std::time::Instant::now();
    loop {
        let a = engine.status_of(&ids[0]);
        let b = engine.status_of(&ids[1]);
        if a == Some(TaskStatus::Running) && b == Some(TaskStatus::Running) {
            break;
        }
        if t0.elapsed() > Duration::from_secs(10) {
            panic!("первые две задачи не стали Running: {a:?}, {b:?}");
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(engine.status_of(&ids[2]), Some(TaskStatus::Queued));
    let t0 = std::time::Instant::now();
    loop {
        let files = store.list_files(&ids[2]).unwrap();
        if files.len() == 4 {
            break;
        }
        if t0.elapsed() > Duration::from_secs(5) {
            panic!(
                "задача в очереди не получила список файлов: {}",
                files.len()
            );
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(
        engine.status_of(&ids[2]),
        Some(TaskStatus::Queued),
        "обход ссылки не должен забирать слот активной задачи"
    );
    let queued_files = store.list_files(&ids[2]).unwrap();
    assert!(
        queued_files
            .iter()
            .all(|f| f.status == FileStatus::Pending && f.bytes_done == 0),
        "файлы задачи в очереди ещё не должны качаться"
    );
    assert_eq!(engine.queue_position(&ids[2]), Some(1));
    // Название из корня ссылки появляется ещё в очереди, без ожидания слота.
    let t0 = std::time::Instant::now();
    loop {
        let title = engine.snapshot_task(&ids[2]).unwrap().and_then(|t| t.title);
        if title.as_deref() == Some("share") {
            break;
        }
        if t0.elapsed() > Duration::from_secs(5) {
            panic!("задача в очереди не получила название корня: {title:?}");
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(engine.status_of(&ids[2]), Some(TaskStatus::Queued));

    // У ожидающей задачи уже есть размер и число файлов, но нет активного
    // времени и средней скорости.
    let queued = engine.snapshot_task(&ids[2]).unwrap().unwrap();
    assert_eq!(queued.total_files, 4);
    assert!(
        queued.total_bytes > 0,
        "размер должен быть известен в очереди"
    );
    assert_eq!(queued.active_ms, 0, "ожидание в очереди не активное время");
    assert_eq!(queued.active_bytes, 0, "в очереди ничего не передаётся");
    assert!(
        queued.average_speed_bps().is_none(),
        "у только что добавленной задачи в очереди не должно быть средней скорости"
    );

    for id in &ids {
        assert_eq!(
            wait_terminal(&engine, id, Duration::from_secs(20)).await,
            TaskStatus::Completed,
            "задача {id} не завершилась"
        );
        assert_eq!(engine.snapshot_files(id).unwrap().len(), 4);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn queue_reports_positions_and_promotes_waiting_task() {
    let mut b = MockBuilder::new("share");
    for i in 0..4 {
        b = b.file(&format!("/q{i}.bin"), gen_data(16_000, 30 + i));
    }
    let mock = b.start().await;
    mock.set_delay_ms(150);
    let tmp = tempfile::tempdir().unwrap();
    let (engine, _store) = make_engine(&mock, tmp.path(), 4);
    let opts = TaskOptions {
        concurrency: Some(1),
        ..Default::default()
    };
    let mut ids = Vec::new();
    for n in 0..4 {
        let dest = tmp.path().join(format!("out{n}"));
        ids.push(
            engine
                .download_now(&mock.link("K"), dest, opts.clone())
                .await
                .unwrap(),
        );
    }
    wait_status(
        &engine,
        &ids[0],
        TaskStatus::Running,
        Duration::from_secs(10),
    )
    .await;
    wait_status(
        &engine,
        &ids[1],
        TaskStatus::Running,
        Duration::from_secs(10),
    )
    .await;
    let t0 = std::time::Instant::now();
    while engine.queue_snapshot().waiting.len() < 2 {
        assert!(
            t0.elapsed() < Duration::from_secs(5),
            "задачи из очереди не зарегистрировались: {:?}",
            engine.queue_snapshot()
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let snap = engine.queue_snapshot();
    assert_eq!(snap.limit, 2);
    assert_eq!(snap.active.len(), 2);
    assert_eq!(snap.waiting, vec![ids[2].clone(), ids[3].clone()]);
    assert_eq!(engine.queue_position(&ids[2]), Some(1));
    assert_eq!(engine.queue_position(&ids[3]), Some(2));
    assert_eq!(engine.queue_position(&ids[0]), None);

    // Четвёртую задачу переносим в начало очереди — она стартует первой.
    assert!(engine.queue_promote(&ids[3]).unwrap());
    assert_eq!(
        engine.queue_snapshot().waiting,
        vec![ids[3].clone(), ids[2].clone()]
    );
    assert_eq!(engine.queue_position(&ids[3]), Some(1));
    assert_eq!(engine.queue_position(&ids[2]), Some(2));

    // Освобождаем один слот (пауза первой задачи): первой должна стартовать
    // перенесённая в начало ids[3], а ids[2] остаётся ждать.
    engine.handle(Command::Pause(ids[0].clone())).await.unwrap();
    wait_status(
        &engine,
        &ids[0],
        TaskStatus::Paused,
        Duration::from_secs(10),
    )
    .await;
    wait_status(
        &engine,
        &ids[3],
        TaskStatus::Running,
        Duration::from_secs(10),
    )
    .await;
    assert_eq!(engine.status_of(&ids[2]), Some(TaskStatus::Queued));
    for id in [&ids[1], &ids[2], &ids[3]] {
        assert_eq!(
            wait_terminal(&engine, id, Duration::from_secs(30)).await,
            TaskStatus::Completed
        );
    }
    for id in &ids {
        assert_eq!(engine.queue_position(id), None);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn queue_limit_setting_starts_waiting_tasks() {
    let mut b = MockBuilder::new("share");
    for i in 0..4 {
        b = b.file(&format!("/q{i}.bin"), gen_data(16_000, 40 + i));
    }
    let mock = b.start().await;
    mock.set_delay_ms(150);
    let tmp = tempfile::tempdir().unwrap();
    let (engine, _store) = make_engine(&mock, tmp.path(), 4);
    let opts = TaskOptions {
        concurrency: Some(1),
        ..Default::default()
    };
    let mut ids = Vec::new();
    for n in 0..3 {
        let dest = tmp.path().join(format!("out{n}"));
        ids.push(
            engine
                .download_now(&mock.link("K"), dest, opts.clone())
                .await
                .unwrap(),
        );
    }
    wait_status(
        &engine,
        &ids[0],
        TaskStatus::Running,
        Duration::from_secs(10),
    )
    .await;
    wait_status(
        &engine,
        &ids[1],
        TaskStatus::Running,
        Duration::from_secs(10),
    )
    .await;
    assert_eq!(engine.status_of(&ids[2]), Some(TaskStatus::Queued));
    assert_eq!(engine.max_active_tasks(), 2);

    // Повышаем лимит на лету: третья задача занимает освободившийся слот.
    engine.set_max_active_tasks(3);
    assert_eq!(engine.max_active_tasks(), 3);
    wait_status(
        &engine,
        &ids[2],
        TaskStatus::Running,
        Duration::from_secs(10),
    )
    .await;
    for id in &ids {
        assert_eq!(
            wait_terminal(&engine, id, Duration::from_secs(30)).await,
            TaskStatus::Completed
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn start_now_preempts_active_task_and_runs_selected() {
    let mut b = MockBuilder::new("share");
    for i in 0..4 {
        b = b.file(&format!("/q{i}.bin"), gen_data(16_000, 50 + i));
    }
    let mock = b.start().await;
    mock.set_delay_ms(150);
    let tmp = tempfile::tempdir().unwrap();
    let (engine, _store) = make_engine(&mock, tmp.path(), 4);
    let opts = TaskOptions {
        concurrency: Some(1),
        ..Default::default()
    };
    let mut ids = Vec::new();
    for n in 0..4 {
        let dest = tmp.path().join(format!("out{n}"));
        ids.push(
            engine
                .download_now(&mock.link("K"), dest, opts.clone())
                .await
                .unwrap(),
        );
    }
    wait_status(
        &engine,
        &ids[0],
        TaskStatus::Running,
        Duration::from_secs(10),
    )
    .await;
    wait_status(
        &engine,
        &ids[1],
        TaskStatus::Running,
        Duration::from_secs(10),
    )
    .await;
    let t0 = std::time::Instant::now();
    while engine.queue_snapshot().waiting.len() < 2 {
        assert!(t0.elapsed() < Duration::from_secs(5));
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    // Явно просим приостановить первую активную задачу.
    let preempted = engine.start_now(&ids[3], Some(&ids[0])).unwrap();
    assert_eq!(preempted.as_deref(), Some(ids[0].as_str()));
    wait_status(
        &engine,
        &ids[0],
        TaskStatus::Paused,
        Duration::from_secs(10),
    )
    .await;
    wait_status(
        &engine,
        &ids[3],
        TaskStatus::Running,
        Duration::from_secs(10),
    )
    .await;
    assert_eq!(engine.status_of(&ids[2]), Some(TaskStatus::Queued));
    for id in [&ids[1], &ids[2], &ids[3]] {
        assert_eq!(
            wait_terminal(&engine, id, Duration::from_secs(30)).await,
            TaskStatus::Completed
        );
    }
    // Неактивную задачу запустить «сейчас» нельзя.
    assert!(engine.start_now(&ids[0], None).is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pause_all_and_resume_all_requeue_tasks() {
    let mut b = MockBuilder::new("share");
    for i in 0..4 {
        b = b.file(&format!("/q{i}.bin"), gen_data(16_000, 60 + i));
    }
    let mock = b.start().await;
    mock.set_delay_ms(100);
    let tmp = tempfile::tempdir().unwrap();
    let (engine, _store) = make_engine(&mock, tmp.path(), 4);
    let opts = TaskOptions {
        concurrency: Some(1),
        ..Default::default()
    };
    let mut ids = Vec::new();
    for n in 0..3 {
        let dest = tmp.path().join(format!("out{n}"));
        ids.push(
            engine
                .download_now(&mock.link("K"), dest, opts.clone())
                .await
                .unwrap(),
        );
    }
    wait_status(
        &engine,
        &ids[0],
        TaskStatus::Running,
        Duration::from_secs(10),
    )
    .await;
    wait_status(
        &engine,
        &ids[1],
        TaskStatus::Running,
        Duration::from_secs(10),
    )
    .await;
    assert_eq!(engine.status_of(&ids[2]), Some(TaskStatus::Queued));

    assert_eq!(engine.pause_all().unwrap(), 3);
    for id in &ids {
        wait_status(&engine, id, TaskStatus::Paused, Duration::from_secs(10)).await;
    }
    // Слот очереди освобождается сразу после записи статуса Paused, поэтому
    // снимок очереди может отстать на миг — ждём, а не проверяем в один шаг.
    let t0 = std::time::Instant::now();
    loop {
        let snap = engine.queue_snapshot();
        if snap.active.is_empty() && snap.waiting.is_empty() {
            break;
        }
        if t0.elapsed() > Duration::from_secs(5) {
            panic!("очередь не очистилась после pause_all: {snap:?}");
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    assert_eq!(engine.resume_all().await.unwrap(), 3);
    for id in &ids {
        assert_eq!(
            wait_terminal(&engine, id, Duration::from_secs(30)).await,
            TaskStatus::Completed
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn same_destination_tasks_do_not_collide() {
    let data: Vec<Vec<u8>> = (0..4).map(|i| gen_data(32_000, 60 + i)).collect();
    let mut b = MockBuilder::new("share");
    for (i, d) in data.iter().enumerate() {
        b = b.file(&format!("/c{i}.bin"), d.clone());
    }
    let mock = b.start().await;
    mock.set_delay_ms(50);
    let tmp = tempfile::tempdir().unwrap();
    let (engine, _store) = make_engine(&mock, tmp.path(), 4);
    let dest = tmp.path().join("out");
    let id1 = engine
        .download_now(&mock.link("K"), dest.clone(), TaskOptions::default())
        .await
        .unwrap();
    let id2 = engine
        .download_now(&mock.link("K"), dest.clone(), TaskOptions::default())
        .await
        .unwrap();
    assert_eq!(
        wait_terminal(&engine, &id1, Duration::from_secs(20)).await,
        TaskStatus::Completed
    );
    assert_eq!(
        wait_terminal(&engine, &id2, Duration::from_secs(20)).await,
        TaskStatus::Completed
    );
    // Каждый файл скачан ровно один раз: вторая задача дождалась блокировки
    // пути и увидела готовый файл с совпавшим хэшем.
    let ranges = mock.ranges();
    for (i, expected) in data.iter().enumerate() {
        let name = format!("/c{i}.bin");
        let n = ranges.iter().filter(|(p, _)| p == &name).count();
        assert_eq!(n, 1, "файл {name} запрошен {n} раз(а): {ranges:?}");
        let got = std::fs::read(dest.join("share").join(format!("c{i}.bin"))).unwrap();
        assert_eq!(&got, expected, "содержимое c{i}.bin повреждено");
        assert!(!dest.join("share").join(format!("c{i}.bin.part")).exists());
    }
    for id in [&id1, &id2] {
        let files = engine.snapshot_files(id).unwrap();
        assert_eq!(files.len(), 4);
        assert!(files.iter().all(|f| f.status == FileStatus::Done));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn wrong_content_range_is_rejected_and_retried_from_zero() {
    let full = gen_data(400_000, 7);
    let mock = MockBuilder::new("share")
        .file("/big.bin", full.clone())
        .start()
        .await;
    mock.set_bad_content_range_once("/big.bin", "bytes 0-249999/400000");
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("out");
    std::fs::create_dir_all(dest.join("share")).unwrap();
    std::fs::write(dest.join("share/big.bin.part"), &full[..150_000]).unwrap();

    let (engine, _store) = make_engine(&mock, tmp.path(), 2);
    let id = engine
        .download_now(&mock.link("K"), dest.clone(), TaskOptions::default())
        .await
        .unwrap();
    let status = wait_terminal(&engine, &id, Duration::from_secs(20)).await;
    assert_eq!(status, TaskStatus::Completed);
    assert_eq!(std::fs::read(dest.join("share/big.bin")).unwrap(), full);

    // Первая попытка с Range отвергнута (начало 0 вместо 150000), .part
    // сброшен, вторая попытка скачала файл с нуля.
    let ranges = mock.ranges();
    assert_eq!(ranges.len(), 2);
    assert_eq!(ranges[0].1.as_deref(), Some("bytes=150000-"));
    assert_eq!(ranges[1].1, None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn wrong_content_range_total_is_rejected() {
    let full = gen_data(3000, 8);
    let mock = MockBuilder::new("share")
        .file("/bad.bin", full.clone())
        .start()
        .await;
    mock.set_bad_content_range_once("/bad.bin", "bytes 100-1099/999999");
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("out");
    std::fs::create_dir_all(dest.join("share")).unwrap();
    let part = dest.join("share/bad.bin.part");
    // Смещение 100: начало диапазона верное, а общий размер — нет.
    std::fs::write(&part, vec![0u8; 100]).unwrap();

    let (engine, _store) = make_engine(&mock, tmp.path(), 2);
    let id = engine
        .download_now(&mock.link("K"), dest.clone(), TaskOptions::default())
        .await
        .unwrap();
    let status = wait_terminal(&engine, &id, Duration::from_secs(20)).await;
    assert_eq!(status, TaskStatus::Completed);
    assert_eq!(std::fs::read(dest.join("share/bad.bin")).unwrap(), full);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn existing_same_size_file_is_not_trusted_without_hash_check() {
    let full = gen_data(20_000, 9);
    let mock = MockBuilder::new("share")
        .file("/good.bin", full.clone())
        .start()
        .await;
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("out");
    std::fs::create_dir_all(dest.join("share")).unwrap();
    // Чужой файл с тем же именем и тем же размером, но другим содержимым.
    std::fs::write(dest.join("share/good.bin"), vec![0xAAu8; full.len()]).unwrap();

    let (engine, _store) = make_engine(&mock, tmp.path(), 2);
    let id = engine
        .download_now(
            &mock.link("K"),
            dest.clone(),
            TaskOptions {
                verify: false,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let status = wait_terminal(&engine, &id, Duration::from_secs(20)).await;
    assert_eq!(status, TaskStatus::Completed);
    // Файл перекачан, а не принят за готовый по одному размеру.
    assert_eq!(std::fs::read(dest.join("share/good.bin")).unwrap(), full);
    assert!(!dest.join("share/good.bin.part").exists());
    assert!(!mock.ranges().is_empty(), "файл должен был скачаться");
}
