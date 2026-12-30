use crate::error::{ApiError, ApiResult};
use crate::models::{DiskInfo, Link, PublicMeta};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use std::sync::{Arc, RwLock};

/// Базовый адрес REST API Яндекс.Диска.
pub const DEFAULT_API_BASE: &str = "https://cloud-api.yandex.net";

/// Таймаут молчания соединения (чтения ответа/потока файла): если данных
/// нет дольше — запрос обрывается ошибкой и движок делает ретрай, вместо
/// бесконечного зависания слота.
pub const DEFAULT_READ_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

/// Отдельный таймаут для PUT-запроса выгрузки. В `reqwest` read-timeout
/// запускается сразу при создании запроса и ждёт заголовки ответа, покрывая
/// в том числе отправку тела: 16 МиБ на канале медленнее ~2,2 Мбит/с
/// отправляются дольше 60 секунд, поэтому обычного таймаута не хватает.
pub const DEFAULT_UPLOAD_READ_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(300);

fn build_http_client(read_timeout: std::time::Duration) -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent(concat!("Diskorust/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(std::time::Duration::from_secs(15))
        .read_timeout(read_timeout)
        .pool_max_idle_per_host(64)
        .pool_idle_timeout(std::time::Duration::from_secs(90))
        .build()
        .expect("не удалось создать HTTP-клиент")
}

/// Клиент API Яндекс.Диска.
///
/// Потокобезопасен, клонируется дёшево (внутри `reqwest::Client`).
#[derive(Clone)]
pub struct DiskClient {
    http: reqwest::Client,
    /// Отдельный клиент для PUT-выгрузки: у неё длинный таймаут на чанк.
    upload_http: reqwest::Client,
    api_base: String,
    /// Токен внутри `Arc<RwLock>`: клоны клиента (движок, сервис) видят его смену.
    token: Arc<RwLock<Option<String>>>,
}

impl Default for DiskClient {
    fn default() -> Self {
        Self::new()
    }
}

impl DiskClient {
    /// Клиент без токена (только публичные ссылки).
    pub fn new() -> Self {
        Self::with_base(DEFAULT_API_BASE, None)
    }

    /// Клиент с OAuth-токеном (свой диск).
    pub fn with_token(token: impl Into<String>) -> Self {
        Self::with_base(DEFAULT_API_BASE, Some(token.into()))
    }

    /// Клиент с произвольным базовым URL (для тестов/wiremock).
    pub fn with_base(api_base: impl Into<String>, token: Option<String>) -> Self {
        Self::with_timeouts(
            api_base,
            token,
            DEFAULT_READ_TIMEOUT,
            DEFAULT_UPLOAD_READ_TIMEOUT,
        )
    }

    /// Клиент с заданным таймаутом API/скачивания; для PUT-выгрузки
    /// используется тот же таймаут (нужно в тестах, чтобы не ждать 300 с).
    #[cfg(test)]
    fn with_base_and_timeout(
        api_base: impl Into<String>,
        token: Option<String>,
        read_timeout: std::time::Duration,
    ) -> Self {
        Self::with_timeouts(api_base, token, read_timeout, read_timeout)
    }

    fn with_timeouts(
        api_base: impl Into<String>,
        token: Option<String>,
        read_timeout: std::time::Duration,
        upload_read_timeout: std::time::Duration,
    ) -> Self {
        let http = build_http_client(read_timeout);
        let upload_http = build_http_client(upload_read_timeout);
        Self {
            http,
            upload_http,
            api_base: api_base.into().trim_end_matches('/').to_string(),
            token: Arc::new(RwLock::new(token)),
        }
    }

    /// Задать/сбросить OAuth-токен (виден всем клонам клиента).
    pub fn set_token(&self, token: Option<String>) {
        *self.token.write().unwrap_or_else(|e| e.into_inner()) = token;
    }

    pub fn token(&self) -> Option<String> {
        self.token.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn has_token(&self) -> bool {
        self.token().is_some()
    }

    /// Внутренний HTTP-клиент (для гео-проверки подключения в `netcheck`).
    pub fn http_client(&self) -> &reqwest::Client {
        &self.http
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}", self.api_base, path)
    }

    fn auth(&self, rb: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match self.token() {
            Some(t) => rb.header(reqwest::header::AUTHORIZATION, format!("OAuth {t}")),
            None => rb,
        }
    }

    /// `Retry-After` ответа в секундах (целое число секунд).
    fn retry_after_secs(resp: &reqwest::Response) -> Option<u64> {
        resp.headers()
            .get(reqwest::header::RETRY_AFTER)?
            .to_str()
            .ok()?
            .trim()
            .parse::<u64>()
            .ok()
    }

    /// Разобрать ответ: 2xx → JSON, иначе → `ApiError::Api` с кодом и текстом.
    async fn parse<T: DeserializeOwned>(resp: reqwest::Response) -> ApiResult<T> {
        let status = resp.status();
        let retry_after = Self::retry_after_secs(&resp);
        let bytes = resp.bytes().await?;
        if status.is_success() {
            serde_json::from_slice(&bytes).map_err(|e| {
                let sample: String = String::from_utf8_lossy(&bytes[..bytes.len().min(200)]).into();
                ApiError::Decode(format!("{e}; ответ начинается с: {sample}"))
            })
        } else {
            Err(Self::error_from_body(status.as_u16(), &bytes, retry_after))
        }
    }

    fn error_from_body(status: u16, bytes: &[u8], retry_after: Option<u64>) -> ApiError {
        #[derive(Deserialize)]
        struct ErrBody {
            error: Option<String>,
            description: Option<String>,
            message: Option<String>,
        }
        let parsed: Option<ErrBody> = serde_json::from_slice(bytes).ok();
        let code = parsed
            .as_ref()
            .and_then(|b| b.error.clone())
            .unwrap_or_else(|| "Unknown".to_string());
        let message = parsed
            .as_ref()
            .and_then(|b| b.description.clone().or_else(|| b.message.clone()))
            .unwrap_or_else(|| {
                String::from_utf8_lossy(&bytes[..bytes.len().min(300)]).into_owned()
            });
        ApiError::Api {
            status,
            code,
            message,
            retry_after,
        }
    }

    // ---------- Публичные ресурсы (без токена) ----------

    /// Метаданные публичного ресурса и первая страница содержимого, если это папка.
    pub async fn public_meta(
        &self,
        public_key: &str,
        path: Option<&str>,
        limit: u32,
        offset: u32,
    ) -> ApiResult<PublicMeta> {
        let limit_s = limit.to_string();
        let offset_s = offset.to_string();
        let mut query: Vec<(&str, &str)> = vec![
            ("public_key", public_key),
            ("limit", &limit_s),
            ("offset", &offset_s),
        ];
        if let Some(p) = path {
            query.push(("path", p));
        }
        let resp = self
            .http
            .get(self.url("/v1/disk/public/resources"))
            .query(&query)
            .send()
            .await?;
        Self::parse(resp).await
    }

    /// Свежая ссылка на скачивание файла из публичного ресурса.
    ///
    /// Ссылку нельзя кэшировать надолго: запрашивать перед каждой попыткой/докачкой.
    pub async fn public_download_href(
        &self,
        public_key: &str,
        path: Option<&str>,
    ) -> ApiResult<String> {
        let mut query: Vec<(&str, &str)> = vec![("public_key", public_key)];
        if let Some(p) = path {
            query.push(("path", p));
        }
        let resp = self
            .http
            .get(self.url("/v1/disk/public/resources/download"))
            .query(&query)
            .send()
            .await?;
        let link: Link = Self::parse(resp).await?;
        Ok(link.href)
    }

    /// Начать скачивание файла по прямой ссылке `href` с докачкой:
    /// при `offset > 0` отправляется `Range: bytes=<offset>-`.
    ///
    /// Ответ (200/206/416/…) обрабатывает вызывающий; сетевые ошибки — здесь.
    pub async fn download_start(&self, href: &str, offset: u64) -> ApiResult<reqwest::Response> {
        let mut rb = self.http.get(href);
        if offset > 0 {
            rb = rb.header(reqwest::header::RANGE, format!("bytes={offset}-"));
        }
        Ok(rb.send().await?)
    }

    // ---------- Свой диск (OAuth) ----------

    /// Информация о диске и пользователе.
    pub async fn disk_info(&self) -> ApiResult<DiskInfo> {
        let resp = self
            .auth(self.http.get(self.url("/v1/disk")))
            .send()
            .await?;
        Self::parse(resp).await
    }

    /// Содержимое папки на своём диске.
    pub async fn list_folder(&self, path: &str, limit: u32, offset: u32) -> ApiResult<PublicMeta> {
        let limit_s = limit.to_string();
        let offset_s = offset.to_string();
        let query: Vec<(&str, &str)> =
            vec![("path", path), ("limit", &limit_s), ("offset", &offset_s)];
        let resp = self
            .auth(self.http.get(self.url("/v1/disk/resources")))
            .query(&query)
            .send()
            .await?;
        Self::parse(resp).await
    }

    /// Свежая ссылка на скачивание файла со своего диска.
    pub async fn download_href(&self, path: &str) -> ApiResult<String> {
        let resp = self
            .auth(
                self.http
                    .get(self.url("/v1/disk/resources/download"))
                    .query(&[("path", path)]),
            )
            .send()
            .await?;
        let link: Link = Self::parse(resp).await?;
        Ok(link.href)
    }

    /// Ссылка для загрузки файла на свой диск.
    pub async fn upload_href(&self, path: &str, overwrite: bool) -> ApiResult<Link> {
        let overwrite_s = if overwrite { "true" } else { "false" };
        let resp = self
            .auth(
                self.http
                    .get(self.url("/v1/disk/resources/upload"))
                    .query(&[("path", path), ("overwrite", overwrite_s)]),
            )
            .send()
            .await?;
        Self::parse(resp).await
    }

    /// Загрузить файл целиком по upload-href (тело — поток байт).
    /// `size` уходит как `Content-Length`; не-2xx → `ApiError::Api`.
    pub async fn upload_put(&self, href: &str, size: u64, body: reqwest::Body) -> ApiResult<()> {
        self.upload_put_chunk(href, 0, size, size, false, body)
            .await
            .map(|_| ())
    }

    /// Загрузить часть файла по upload-href. `ranged=true` добавляет заголовок
    /// `Content-Range: bytes <offset>-<end>/<total>` (докачка чанками).
    /// Возвращает HTTP-код успешного ответа (`200`/`201`/`202`), чтобы
    /// вызывающий различал «файл создан» и `202 Accepted` (ещё не перенесён).
    pub async fn upload_put_chunk(
        &self,
        href: &str,
        offset: u64,
        len: u64,
        total: u64,
        ranged: bool,
        body: reqwest::Body,
    ) -> ApiResult<u16> {
        let mut rb = self
            .upload_http
            .put(href)
            .header(reqwest::header::CONTENT_LENGTH, len);
        if ranged {
            let end = offset.saturating_add(len.max(1)) - 1;
            rb = rb.header(
                reqwest::header::CONTENT_RANGE,
                format!("bytes {offset}-{end}/{total}"),
            );
        }
        let resp = rb.body(body).send().await?;
        let status = resp.status();
        if status.is_success() {
            return Ok(status.as_u16());
        }
        let retry_after = Self::retry_after_secs(&resp);
        let bytes = resp.bytes().await?;
        Err(Self::error_from_body(status.as_u16(), &bytes, retry_after))
    }

    /// Метаданные файла на своём Диске для проверки выгрузки: размер и md5
    /// (`GET /v1/disk/resources?path=…&fields=size,md5`).
    pub async fn resource_size_md5(&self, path: &str) -> ApiResult<PublicMeta> {
        let resp = self
            .auth(
                self.http
                    .get(self.url("/v1/disk/resources"))
                    .query(&[("path", path), ("fields", "size,md5")]),
            )
            .send()
            .await?;
        Self::parse(resp).await
    }

    /// Опубликовать ресурс на своём диске (открыть публичный доступ).
    pub async fn publish(&self, path: &str) -> ApiResult<Link> {
        let resp = self
            .auth(
                self.http
                    .put(self.url("/v1/disk/resources/publish"))
                    .query(&[("path", path)]),
            )
            .send()
            .await?;
        Self::parse(resp).await
    }

    /// Закрыть публичный доступ к ресурсу.
    pub async fn unpublish(&self, path: &str) -> ApiResult<()> {
        let resp = self
            .auth(
                self.http
                    .put(self.url("/v1/disk/resources/unpublish"))
                    .query(&[("path", path)]),
            )
            .send()
            .await?;
        let status = resp.status();
        if status.is_success() {
            return Ok(());
        }
        let retry_after = Self::retry_after_secs(&resp);
        let bytes = resp.bytes().await?;
        Err(Self::error_from_body(status.as_u16(), &bytes, retry_after))
    }

    /// Публичные ссылка и ключ ресурса (`fields=public_key,public_url`).
    pub async fn resource_public(&self, path: &str) -> ApiResult<(Option<String>, Option<String>)> {
        let resp = self
            .auth(
                self.http
                    .get(self.url("/v1/disk/resources"))
                    .query(&[("path", path), ("fields", "public_key,public_url")]),
            )
            .send()
            .await?;
        let meta: PublicMeta = Self::parse(resp).await?;
        Ok((meta.public_url, meta.public_key))
    }

    /// Создать папку на своём диске (409 «уже существует» считается успехом).
    pub async fn create_folder(&self, path: &str) -> ApiResult<()> {
        let resp = self
            .auth(
                self.http
                    .put(self.url("/v1/disk/resources"))
                    .query(&[("path", path)]),
            )
            .send()
            .await?;
        let status = resp.status();
        if status.is_success() {
            return Ok(());
        }
        let retry_after = Self::retry_after_secs(&resp);
        let bytes = resp.bytes().await?;
        let err = Self::error_from_body(status.as_u16(), &bytes, retry_after);
        if matches!(&err, ApiError::Api { status: 409, .. }) {
            Ok(())
        } else {
            Err(err)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[tokio::test]
    async fn public_meta_parses_and_paginates() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/disk/public/resources"))
            .and(query_param("public_key", "abc"))
            .and(query_param("offset", "100"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "name": "share",
                "type": "dir",
                "path": "/",
                "_embedded": {
                    "limit": 100, "offset": 100, "total": 101,
                    "items": [
                        {"name": "last.bin", "type": "file", "path": "/last.bin", "size": 42, "md5": "d41d8cd98f00b204e9800998ecf8427e"}
                    ]
                }
            })))
            .expect(1)
            .mount(&server)
            .await;

        let client = DiskClient::with_base(server.uri(), None);
        let meta = client.public_meta("abc", None, 100, 100).await.unwrap();
        assert!(meta.is_dir());
        let list = meta.embedded.unwrap();
        assert_eq!(list.total, 101);
        assert_eq!(list.items.len(), 1);
        assert_eq!(list.items[0].size, Some(42));
    }

    #[tokio::test]
    async fn public_download_href_returns_href() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/disk/public/resources/download"))
            .and(query_param("public_key", "abc"))
            .and(query_param("path", "/foo/bar.bin"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "href": "https://downloader.dst.yandex.ru/disk/xyz",
                "method": "GET",
                "templated": false
            })))
            .mount(&server)
            .await;

        let client = DiskClient::with_base(server.uri(), None);
        let href = client
            .public_download_href("abc", Some("/foo/bar.bin"))
            .await
            .unwrap();
        assert_eq!(href, "https://downloader.dst.yandex.ru/disk/xyz");
    }

    #[tokio::test]
    async fn errors_mapped_to_api_error() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/disk/public/resources"))
            .respond_with(ResponseTemplate::new(404).set_body_json(serde_json::json!({
                "error": "DiskNotFoundError",
                "description": "Ресурс не найден"
            })))
            .mount(&server)
            .await;

        let client = DiskClient::with_base(server.uri(), None);
        let err = client.public_meta("nope", None, 20, 0).await.unwrap_err();
        assert!(err.is_not_found());
        assert!(!err.is_retryable());
        assert!(err.to_string().contains("DiskNotFoundError"));
    }

    #[tokio::test]
    async fn publish_unpublish_and_public_fields() {
        let server = MockServer::start().await;
        Mock::given(method("PUT"))
            .and(path("/v1/disk/resources/publish"))
            .and(query_param("path", "/backups/ролик"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "href": "https://cloud-api.yandex.net/v1/disk/resources?path=disk%3A%2Fbackups",
                "method": "GET",
                "templated": false
            })))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/v1/disk/resources"))
            .and(query_param("fields", "public_key,public_url"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "path": "disk:/backups/ролик",
                "public_key": "AbCd123",
                "public_url": "https://yadi.sk/d/AbCd123"
            })))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("PUT"))
            .and(path("/v1/disk/resources/unpublish"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "href": "https://cloud-api.yandex.net/v1/disk/resources?path=disk%3A%2Fbackups",
                "method": "GET",
                "templated": false
            })))
            .expect(1)
            .mount(&server)
            .await;

        let client = DiskClient::with_base(server.uri(), Some("tok".into()));
        let link = client.publish("/backups/ролик").await.unwrap();
        assert!(link.href.contains("resources"));
        let (url, key) = client.resource_public("/backups/ролик").await.unwrap();
        assert_eq!(url.as_deref(), Some("https://yadi.sk/d/AbCd123"));
        assert_eq!(key.as_deref(), Some("AbCd123"));
        client.unpublish("/backups/ролик").await.unwrap();
    }

    #[tokio::test]
    async fn upload_put_sends_body_and_maps_errors() {
        let server = MockServer::start().await;
        Mock::given(method("PUT"))
            .and(path("/up/ok"))
            .and(wiremock::matchers::header("content-length", "5"))
            .respond_with(ResponseTemplate::new(201))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("PUT"))
            .and(path("/up/conflict"))
            .respond_with(ResponseTemplate::new(409).set_body_json(serde_json::json!({
                "error": "DiskPathExistsError", "description": "уже есть"
            })))
            .mount(&server)
            .await;

        let client = DiskClient::with_base(server.uri(), None);
        let href = format!("{}/up/ok", server.uri());
        client
            .upload_put(&href, 5, reqwest::Body::from("hello"))
            .await
            .unwrap();
        let href = format!("{}/up/conflict", server.uri());
        let err = client
            .upload_put(&href, 5, reqwest::Body::from("hello"))
            .await
            .unwrap_err();
        assert_eq!(err.status(), Some(409));
        assert!(err.to_string().contains("DiskPathExistsError"));
    }

    #[tokio::test]
    async fn upload_put_chunk_sends_content_range_and_returns_202() {
        let server = MockServer::start().await;
        Mock::given(method("PUT"))
            .and(path("/up/range"))
            .and(wiremock::matchers::header("content-range", "bytes 5-9/20"))
            .and(wiremock::matchers::header("content-length", "5"))
            .respond_with(ResponseTemplate::new(202))
            .expect(1)
            .mount(&server)
            .await;

        let client = DiskClient::with_base(server.uri(), None);
        let href = format!("{}/up/range", server.uri());
        let code = client
            .upload_put_chunk(&href, 5, 5, 20, true, reqwest::Body::from("world"))
            .await
            .unwrap();
        assert_eq!(code, 202);
    }

    #[tokio::test]
    async fn retryable_on_429_and_5xx() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/disk/public/resources/download"))
            .respond_with(
                ResponseTemplate::new(429)
                    .insert_header("Retry-After", "3")
                    .set_body_json(serde_json::json!({
                        "error": "TooManyRequests", "description": "подождите"
                    })),
            )
            .mount(&server)
            .await;

        let client = DiskClient::with_base(server.uri(), None);
        let err = client.public_download_href("abc", None).await.unwrap_err();
        assert!(err.is_retryable());
        assert_eq!(err.status(), Some(429));
        // Заголовок Retry-After сохраняется в ошибке (для повторов листинга).
        assert_eq!(err.retry_after(), Some(3));
    }
}

#[cfg(test)]
mod stall_tests {
    use super::*;
    use std::io::{Read, Write};
    use std::time::Duration;

    /// Сервер отдаёт заголовки и первый кусок тела, потом молчит: чтение
    /// обязано оборваться ошибкой по read_timeout, а не висеть вечно.
    #[tokio::test]
    async fn stalled_response_body_times_out() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            if let Ok((mut s, _)) = listener.accept() {
                let mut buf = [0u8; 1024];
                let _ = s.read(&mut buf);
                let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100000\r\n\r\nfirst");
                let _ = s.flush();
                std::thread::sleep(Duration::from_secs(3));
            }
        });
        let client = DiskClient::with_base_and_timeout(
            format!("http://{addr}"),
            None,
            Duration::from_millis(300),
        );
        let mut resp = client
            .download_start(&format!("http://{addr}/file"), 0)
            .await
            .unwrap();
        let first = resp.chunk().await.unwrap();
        assert_eq!(first.as_deref(), Some(&b"first"[..]));
        let next = tokio::time::timeout(Duration::from_secs(2), resp.chunk()).await;
        match next {
            Ok(Err(_)) => {}
            other => panic!("ожидалась ошибка чтения по таймауту, получено {other:?}"),
        }
    }

    /// PUT-выгрузка должна ходить через клиент с отдельным upload-таймаутом,
    /// а не через общий 5-секундный клиент API.
    #[tokio::test]
    async fn upload_put_uses_separate_upload_timeout() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            if let Ok((mut s, _)) = listener.accept() {
                let mut buf = [0u8; 1024];
                let _ = s.read(&mut buf);
                std::thread::sleep(Duration::from_millis(1500));
                let _ = s.write_all(b"HTTP/1.1 201 Created\r\nContent-Length: 0\r\n\r\n");
                let _ = s.flush();
            }
        });
        let client = DiskClient::with_timeouts(
            format!("http://{addr}"),
            None,
            Duration::from_secs(5),
            Duration::from_millis(300),
        );
        let started = std::time::Instant::now();
        let err = client
            .upload_put(
                &format!("http://{addr}/put"),
                5,
                reqwest::Body::from("hello"),
            )
            .await
            .unwrap_err();
        match &err {
            ApiError::Http(e) => assert!(e.is_timeout(), "ожидался таймаут, получено {e:?}"),
            other => panic!("ожидалась сетевая ошибка таймаута, получено {other:?}"),
        }
        assert!(
            started.elapsed() < Duration::from_millis(1200),
            "выгрузка должна оборваться по upload-таймауту (300 мс), а не ждать 5 с"
        );
    }
}
