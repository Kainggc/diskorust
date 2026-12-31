//! Контрольный HTTP-сервер на loopback (127.0.0.1) с Bearer-токеном.
//!
//! Его поднимает GUI-процесс; `diskorust-mcp` и `diskorust-cli` ходят сюда через
//! `ControlClient`. Порт и токен — в `control.json` (см. `control.rs`).

use crate::control::{ControlInfo, write_control_info};
use crate::dto::*;
use crate::service::AppService;
use axum::extract::{Path as AxPath, Query, Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::oneshot;
use yd_core::{CoreError, CoreResult, Task};

#[derive(Clone)]
struct ApiState {
    svc: Arc<AppService>,
    token: Arc<String>,
}

/// Запущенный контрольный сервер. Останавливать через `stop()`.
pub struct ControlServer {
    info: ControlInfo,
    control_json: PathBuf,
    shutdown: Option<oneshot::Sender<()>>,
    join: Option<tokio::task::JoinHandle<()>>,
}

impl ControlServer {
    pub fn info(&self) -> &ControlInfo {
        &self.info
    }

    pub fn port(&self) -> u16 {
        self.info.port
    }

    /// Остановить сервер и убрать `control.json`.
    pub async fn stop(mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
        if let Some(j) = self.join.take() {
            let _ = j.await;
        }
        crate::control::remove_control_info(&self.control_json);
    }
}

impl Drop for ControlServer {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
        crate::control::remove_control_info(&self.control_json);
    }
}

/// Ошибка API в конверте `{"error": {"code", "message"}}`.
struct ApiErr(StatusCode, ErrorEnvelope);

impl ApiErr {
    fn new(status: StatusCode, code: &str, message: impl Into<String>) -> Self {
        Self(status, ErrorEnvelope::new(code, message))
    }
}

impl IntoResponse for ApiErr {
    fn into_response(self) -> Response {
        (self.0, Json(self.1)).into_response()
    }
}

impl From<CoreError> for ApiErr {
    fn from(e: CoreError) -> Self {
        let (status, code) = match &e {
            CoreError::NotFound(_) => (StatusCode::NOT_FOUND, "not_found"),
            CoreError::InvalidInput(_) => (StatusCode::BAD_REQUEST, "bad_request"),
            CoreError::Api(_) => (StatusCode::BAD_GATEWAY, "api_error"),
            _ => (StatusCode::INTERNAL_SERVER_ERROR, "internal"),
        };
        ApiErr::new(status, code, e.to_string())
    }
}

/// Сравнение токена constant-time (subtle): сравниваем SHA-256 обоих значений,
/// чтобы не было раннего выхода ни по длине, ни по первому несовпавшему байту.
fn token_matches(given: &str, expected: &str) -> bool {
    use sha2::{Digest, Sha256};
    use subtle::ConstantTimeEq;
    let a = Sha256::digest(given.as_bytes());
    let b = Sha256::digest(expected.as_bytes());
    bool::from(a.as_slice().ct_eq(b.as_slice()))
}

async fn require_auth(State(st): State<ApiState>, req: Request, next: Next) -> Response {
    let given = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "));
    match given {
        Some(t) if token_matches(t.trim(), &st.token) => next.run(req).await,
        _ => ApiErr::new(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "нужен заголовок Authorization: Bearer <токен из control.json>",
        )
        .into_response(),
    }
}

// ---------- Обработчики ----------

async fn h_status(State(st): State<ApiState>) -> Result<Json<StatusResponse>, ApiErr> {
    Ok(Json(st.svc.status()?))
}

async fn h_list_tasks(State(st): State<ApiState>) -> Result<Json<Vec<Task>>, ApiErr> {
    Ok(Json(st.svc.list_tasks()?))
}

async fn h_get_task(
    State(st): State<ApiState>,
    AxPath(id): AxPath<String>,
    Query(q): Query<HashMap<String, String>>,
) -> Result<Json<TaskDetail>, ApiErr> {
    let only_failed = matches!(
        q.get("only_failed").map(String::as_str),
        Some("true") | Some("1")
    );
    // Окно файлов: `?offset=0&limit=400`; по умолчанию 100 (у больших задач
    // весь список — мегабайты JSON); `limit=0` — явно весь список.
    let offset: u32 = q.get("offset").and_then(|s| s.parse().ok()).unwrap_or(0);
    let limit: u32 = q
        .get("limit")
        .and_then(|s| s.parse().ok())
        .unwrap_or(crate::dto::DEFAULT_TASK_FILES_LIMIT);
    Ok(Json(st.svc.task_detail_page(
        &id,
        only_failed,
        offset,
        limit,
    )?))
}

async fn h_rename(
    State(st): State<ApiState>,
    AxPath(id): AxPath<String>,
    Json(req): Json<RenameTaskRequest>,
) -> Result<Json<TaskDetail>, ApiErr> {
    Ok(Json(st.svc.rename_task(&id, req.title)?))
}

async fn h_create_download(
    State(st): State<ApiState>,
    Json(req): Json<CreateDownloadRequest>,
) -> Result<(StatusCode, Json<TaskAccepted>), ApiErr> {
    let task_id = st.svc.create_download(req).await?;
    Ok((StatusCode::ACCEPTED, Json(TaskAccepted { task_id })))
}

async fn h_create_upload(
    State(st): State<ApiState>,
    Json(req): Json<CreateUploadRequest>,
) -> Result<(StatusCode, Json<TaskAccepted>), ApiErr> {
    let task_id = st.svc.create_upload(req).await?;
    Ok((StatusCode::ACCEPTED, Json(TaskAccepted { task_id })))
}

async fn h_create_folder(
    State(st): State<ApiState>,
    Json(req): Json<CreateFolderRequest>,
) -> Result<Json<OkResponse>, ApiErr> {
    st.svc.create_remote_folder(&req.path).await?;
    Ok(Json(OkResponse::new()))
}

async fn h_device_start(State(st): State<ApiState>) -> Result<Json<DeviceState>, ApiErr> {
    Ok(Json(st.svc.device_start().await?))
}

async fn h_device_status(State(st): State<ApiState>) -> Result<Json<DeviceState>, ApiErr> {
    Ok(Json(st.svc.device_state()))
}

async fn h_skip_files(
    State(st): State<ApiState>,
    AxPath(id): AxPath<String>,
    Json(req): Json<SkipFilesRequest>,
) -> Result<Json<OkResponse>, ApiErr> {
    st.svc.set_files_skipped(&id, &req.indices, req.skipped)?;
    Ok(Json(OkResponse::new()))
}

async fn h_publish(
    State(st): State<ApiState>,
    AxPath(id): AxPath<String>,
) -> Result<Json<PublishResponse>, ApiErr> {
    Ok(Json(st.svc.publish_task(&id).await?))
}

async fn h_stored_links(
    State(st): State<ApiState>,
    AxPath(id): AxPath<String>,
) -> Result<Json<PublishResponse>, ApiErr> {
    let links = st.svc.stored_public_links(&id)?;
    Ok(Json(PublishResponse { links }))
}

async fn h_unpublish(
    State(st): State<ApiState>,
    AxPath(id): AxPath<String>,
) -> Result<Json<OkResponse>, ApiErr> {
    st.svc.unpublish_task(&id).await?;
    Ok(Json(OkResponse::new()))
}

async fn h_pause(
    State(st): State<ApiState>,
    AxPath(id): AxPath<String>,
) -> Result<Json<OkResponse>, ApiErr> {
    st.svc.pause(&id).await?;
    Ok(Json(OkResponse::new()))
}

async fn h_resume(
    State(st): State<ApiState>,
    AxPath(id): AxPath<String>,
) -> Result<Json<OkResponse>, ApiErr> {
    st.svc.resume(&id).await?;
    Ok(Json(OkResponse::new()))
}

async fn h_queue(State(st): State<ApiState>) -> Result<Json<QueueStatus>, ApiErr> {
    Ok(Json(st.svc.queue_status()))
}

async fn h_promote(
    State(st): State<ApiState>,
    AxPath(id): AxPath<String>,
) -> Result<Json<OkResponse>, ApiErr> {
    st.svc.promote_task(&id)?;
    Ok(Json(OkResponse::new()))
}

async fn h_start_now(
    State(st): State<ApiState>,
    AxPath(id): AxPath<String>,
    Json(req): Json<StartNowRequest>,
) -> Result<Json<StartNowResponse>, ApiErr> {
    Ok(Json(
        st.svc.start_now_task(&id, req.preempt_task_id.as_deref())?,
    ))
}

async fn h_pause_all(State(st): State<ApiState>) -> Result<Json<QueueActionResponse>, ApiErr> {
    Ok(Json(st.svc.pause_all_tasks()?))
}

async fn h_resume_all(State(st): State<ApiState>) -> Result<Json<QueueActionResponse>, ApiErr> {
    Ok(Json(st.svc.resume_all_tasks().await?))
}

async fn h_cancel(
    State(st): State<ApiState>,
    AxPath(id): AxPath<String>,
) -> Result<Json<OkResponse>, ApiErr> {
    st.svc.cancel(&id).await?;
    Ok(Json(OkResponse::new()))
}

async fn h_verify(
    State(st): State<ApiState>,
    AxPath(id): AxPath<String>,
) -> Result<Json<OkResponse>, ApiErr> {
    st.svc.verify(&id).await?;
    Ok(Json(OkResponse::new()))
}

async fn h_rescan(
    State(st): State<ApiState>,
    AxPath(id): AxPath<String>,
) -> Result<Json<RescanResponse>, ApiErr> {
    Ok(Json(st.svc.rescan_download(&id).await?))
}

async fn h_auto_rescan(
    State(st): State<ApiState>,
    AxPath(id): AxPath<String>,
    Json(req): Json<AutoRescanRequest>,
) -> Result<Json<Task>, ApiErr> {
    Ok(Json(st.svc.set_auto_rescan(
        &id,
        req.enabled,
        req.interval_minutes,
    )?))
}

async fn h_delete_task(
    State(st): State<ApiState>,
    AxPath(id): AxPath<String>,
) -> Result<Json<OkResponse>, ApiErr> {
    st.svc.remove(&id).await?;
    Ok(Json(OkResponse::new()))
}

async fn h_get_settings(State(st): State<ApiState>) -> Result<Json<SettingsResponse>, ApiErr> {
    Ok(Json(st.svc.settings_response()))
}

async fn h_patch_settings(
    State(st): State<ApiState>,
    Json(patch): Json<SettingsPatch>,
) -> Result<Json<SettingsResponse>, ApiErr> {
    Ok(Json(st.svc.update_settings(&patch)?))
}

/// Собрать ответ об аккаунте: 401/403 от Яндекса — токен отклонён
/// (`auth_error = true`, `connected = false`), остальные ошибки проверки
/// (сеть, 429, 5xx) — токен остаётся сохранённым (`connected = token_present`,
/// `error = Some(...)`, `account = None`), чтобы GUI/CLI не писали «не подключён».
fn account_response(
    result: Result<yd_api::DiskInfo, yd_api::ApiError>,
    token_present: bool,
) -> AccountResponse {
    match result {
        Ok(info) => AccountResponse {
            connected: true,
            token_present: true,
            account: Some(info),
            auth_error: false,
            error: None,
        },
        Err(e) if matches!(e.status(), Some(401) | Some(403)) && token_present => AccountResponse {
            connected: false,
            token_present,
            account: None,
            auth_error: true,
            error: Some(e.to_string()),
        },
        Err(e) => AccountResponse {
            connected: token_present,
            token_present,
            account: None,
            auth_error: false,
            error: Some(e.to_string()),
        },
    }
}

async fn h_account(State(st): State<ApiState>) -> Result<Json<AccountResponse>, ApiErr> {
    let token_present = st.svc.token_present();
    let res = st.svc.account_info().await;
    Ok(Json(account_response(res, token_present)))
}

async fn h_set_token(
    State(st): State<ApiState>,
    Json(req): Json<SetTokenRequest>,
) -> Result<Json<AccountResponse>, ApiErr> {
    match st.svc.set_token(&req.token).await {
        Ok(info) => Ok(Json(AccountResponse {
            connected: true,
            token_present: true,
            account: Some(info),
            auth_error: false,
            error: None,
        })),
        Err(e) => Err(map_set_token_error(e)),
    }
}

/// Ошибка `set_token`: неверный/пустой токен — 400 `bad_token`, сбой
/// сохранения в диспетчере учётных данных — 500 `token_save_failed`,
/// остальное (сеть, 429, 5xx) — 502 `yandex_api` (это не «неверный токен»).
fn map_set_token_error(e: yd_api::ApiError) -> ApiErr {
    if let yd_api::ApiError::Api { status, code, .. } = &e {
        if *status == 400 && matches!(code.as_str(), "EmptyToken" | "BadToken") {
            return ApiErr::new(StatusCode::BAD_REQUEST, "bad_token", e.to_string());
        }
        if code == "TokenSaveFailed" {
            return ApiErr::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "token_save_failed",
                e.to_string(),
            );
        }
    }
    ApiErr::new(StatusCode::BAD_GATEWAY, "yandex_api", e.to_string())
}

async fn h_logout(State(st): State<ApiState>) -> Result<Json<AccountResponse>, ApiErr> {
    st.svc.logout();
    Ok(Json(AccountResponse {
        connected: false,
        token_present: false,
        account: None,
        auth_error: false,
        error: None,
    }))
}

async fn h_remote(
    State(st): State<ApiState>,
    Query(q): Query<HashMap<String, String>>,
) -> Result<Json<yd_api::PublicMeta>, ApiErr> {
    let path = q.get("path").cloned().unwrap_or_else(|| "/".to_string());
    let limit: u32 = q.get("limit").and_then(|s| s.parse().ok()).unwrap_or(100);
    let offset: u32 = q.get("offset").and_then(|s| s.parse().ok()).unwrap_or(0);
    match st.svc.list_remote(&path, limit, offset).await {
        Ok(meta) => Ok(Json(meta)),
        Err(e) if e.status() == Some(401) => Err(ApiErr::new(
            StatusCode::BAD_REQUEST,
            "no_token",
            e.to_string(),
        )),
        Err(e) => Err(ApiErr::new(
            StatusCode::BAD_GATEWAY,
            "yandex_api",
            e.to_string(),
        )),
    }
}

async fn h_check_updates(State(st): State<ApiState>) -> Result<Json<UpdateStatus>, ApiErr> {
    st.svc.check_updates().await.map(Json).map_err(|e| {
        ApiErr::new(
            StatusCode::BAD_GATEWAY,
            "update_check_failed",
            e.to_string(),
        )
    })
}

async fn h_connection(State(st): State<ApiState>) -> Result<Json<ConnectionResponse>, ApiErr> {
    match st.svc.connection_info().await {
        Ok(info) => Ok(Json(info)),
        Err(e) => Err(ApiErr::new(
            StatusCode::BAD_GATEWAY,
            "geo_unavailable",
            e.to_string(),
        )),
    }
}

fn router(st: ApiState) -> Router {
    let auth_state = st.clone();
    Router::new()
        .route("/api/v1/status", get(h_status))
        .route("/api/v1/queue", get(h_queue))
        .route("/api/v1/queue/pause-all", post(h_pause_all))
        .route("/api/v1/queue/resume-all", post(h_resume_all))
        .route("/api/v1/tasks", get(h_list_tasks))
        .route("/api/v1/tasks/{id}", get(h_get_task).delete(h_delete_task))
        .route("/api/v1/tasks/{id}/title", patch(h_rename))
        .route("/api/v1/tasks/{id}/pause", post(h_pause))
        .route("/api/v1/tasks/{id}/resume", post(h_resume))
        .route("/api/v1/tasks/{id}/promote", post(h_promote))
        .route("/api/v1/tasks/{id}/start-now", post(h_start_now))
        .route("/api/v1/tasks/{id}/cancel", post(h_cancel))
        .route("/api/v1/tasks/{id}/verify", post(h_verify))
        .route("/api/v1/tasks/{id}/rescan", post(h_rescan))
        .route("/api/v1/tasks/{id}/auto-rescan", post(h_auto_rescan))
        .route("/api/v1/tasks/{id}/files/skip", post(h_skip_files))
        .route(
            "/api/v1/tasks/{id}/publish",
            post(h_publish).get(h_stored_links).delete(h_unpublish),
        )
        .route("/api/v1/downloads", post(h_create_download))
        .route("/api/v1/uploads", post(h_create_upload))
        .route(
            "/api/v1/settings",
            get(h_get_settings).patch(h_patch_settings),
        )
        .route("/api/v1/connection", get(h_connection))
        .route("/api/v1/updates", get(h_check_updates))
        .route("/api/v1/account", get(h_account).delete(h_logout))
        .route("/api/v1/account/token", post(h_set_token))
        .route(
            "/api/v1/account/device",
            post(h_device_start).get(h_device_status),
        )
        .route("/api/v1/remote", get(h_remote).put(h_create_folder))
        .with_state(st)
        .layer(middleware::from_fn_with_state(auth_state, require_auth))
}

/// Поднять сервер на случайном порту loopback и записать `control.json`.
pub(crate) async fn start(svc: Arc<AppService>) -> CoreResult<ControlServer> {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
    let addr = listener.local_addr()?;
    let info = ControlInfo::new(addr.port(), std::process::id());
    let control_json = svc.paths().control_json();
    write_control_info(&control_json, &info)?;

    let st = ApiState {
        svc,
        token: Arc::new(info.token.clone()),
    };
    let app = router(st);
    let (tx, rx) = oneshot::channel::<()>();
    let join = tokio::spawn(async move {
        let res = axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                let _ = rx.await;
            })
            .await;
        if let Err(e) = res {
            tracing::warn!("контрольный сервер завершился с ошибкой: {e}");
        }
    });
    Ok(ControlServer {
        info,
        control_json,
        shutdown: Some(tx),
        join: Some(join),
    })
}

#[cfg(test)]
mod tests {
    use super::{account_response, token_matches};
    use yd_api::{ApiError, DiskInfo};

    fn api_err(status: u16) -> ApiError {
        ApiError::Api {
            status,
            code: "Test".into(),
            message: format!("HTTP {status}"),
            retry_after: None,
        }
    }

    #[test]
    fn token_compare() {
        assert!(token_matches("abc123", "abc123"));
        assert!(!token_matches("abc123", "abc124"));
        assert!(!token_matches("abc", "abc123"));
        assert!(!token_matches("", "x"));
    }

    #[test]
    fn account_error_is_auth_only_for_401_403() {
        let no_token = account_response(Err(api_err(401)), false);
        assert!(!no_token.connected);
        assert!(!no_token.token_present);
        assert!(!no_token.auth_error);

        let denied = account_response(Err(api_err(401)), true);
        assert!(!denied.connected);
        assert!(denied.token_present);
        assert!(denied.auth_error);
        assert!(denied.error.is_some());

        let forbidden = account_response(Err(api_err(403)), true);
        assert!(forbidden.auth_error);
        assert!(!forbidden.connected);

        for status in [429u16, 500, 502, 503] {
            let transient = account_response(Err(api_err(status)), true);
            assert!(
                transient.connected,
                "status {status}: токен остаётся подключённым"
            );
            assert!(transient.token_present);
            assert!(!transient.auth_error);
            assert!(transient.account.is_none());
            assert!(transient.error.is_some());
        }

        let ok = account_response(
            Ok(DiskInfo {
                total_space: 1,
                used_space: 0,
                trashed_size: None,
                user: None,
            }),
            true,
        );
        assert!(ok.connected);
        assert!(!ok.auth_error);
        assert!(ok.error.is_none());
        assert!(ok.account.is_some());
    }
}
