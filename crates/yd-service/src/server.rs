//! Контрольный HTTP-сервер на loopback (127.0.0.1) с Bearer-токеном.
//!
//! Его поднимает GUI-процесс; `yadirust-mcp` и `yd` ходят сюда через
//! `ControlClient`. Порт и токен — в `control.json` (см. `control.rs`).

use crate::control::{ControlInfo, write_control_info};
use crate::dto::*;
use crate::service::AppService;
use axum::extract::{Path as AxPath, Query, Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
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
            _ => (StatusCode::INTERNAL_SERVER_ERROR, "internal"),
        };
        ApiErr::new(status, code, e.to_string())
    }
}

/// Сравнение токена без раннего выхода (constant-time по длине и байтам).
fn token_matches(given: &str, expected: &str) -> bool {
    let (a, b) = (given.as_bytes(), expected.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for i in 0..a.len() {
        diff |= a[i] ^ b[i];
    }
    diff == 0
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
    Ok(Json(st.svc.task_detail(&id, only_failed)?))
}

async fn h_create_download(
    State(st): State<ApiState>,
    Json(req): Json<CreateDownloadRequest>,
) -> Result<(StatusCode, Json<TaskAccepted>), ApiErr> {
    let task_id = st.svc.create_download(req).await?;
    Ok((StatusCode::ACCEPTED, Json(TaskAccepted { task_id })))
}

async fn h_create_upload(
    State(_st): State<ApiState>,
    Json(_req): Json<CreateUploadRequest>,
) -> Result<Json<TaskAccepted>, ApiErr> {
    Err(ApiErr::new(
        StatusCode::NOT_IMPLEMENTED,
        "not_implemented",
        "выгрузка на Диск — этап 10, пока не реализовано",
    ))
}

async fn h_pause(State(st): State<ApiState>, AxPath(id): AxPath<String>) -> Result<Json<OkResponse>, ApiErr> {
    st.svc.pause(&id).await?;
    Ok(Json(OkResponse::new()))
}

async fn h_resume(State(st): State<ApiState>, AxPath(id): AxPath<String>) -> Result<Json<OkResponse>, ApiErr> {
    st.svc.resume(&id).await?;
    Ok(Json(OkResponse::new()))
}

async fn h_cancel(State(st): State<ApiState>, AxPath(id): AxPath<String>) -> Result<Json<OkResponse>, ApiErr> {
    st.svc.cancel(&id).await?;
    Ok(Json(OkResponse::new()))
}

async fn h_verify(State(st): State<ApiState>, AxPath(id): AxPath<String>) -> Result<Json<OkResponse>, ApiErr> {
    st.svc.verify(&id).await?;
    Ok(Json(OkResponse::new()))
}

async fn h_delete_task(State(st): State<ApiState>, AxPath(id): AxPath<String>) -> Result<Json<OkResponse>, ApiErr> {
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
        .route("/api/v1/tasks", get(h_list_tasks))
        .route("/api/v1/tasks/{id}", get(h_get_task).delete(h_delete_task))
        .route("/api/v1/tasks/{id}/pause", post(h_pause))
        .route("/api/v1/tasks/{id}/resume", post(h_resume))
        .route("/api/v1/tasks/{id}/cancel", post(h_cancel))
        .route("/api/v1/tasks/{id}/verify", post(h_verify))
        .route("/api/v1/downloads", post(h_create_download))
        .route("/api/v1/uploads", post(h_create_upload))
        .route("/api/v1/settings", get(h_get_settings).patch(h_patch_settings))
        .route("/api/v1/connection", get(h_connection))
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
    use super::token_matches;

    #[test]
    fn token_compare() {
        assert!(token_matches("abc123", "abc123"));
        assert!(!token_matches("abc123", "abc124"));
        assert!(!token_matches("abc", "abc123"));
        assert!(!token_matches("", "x"));
    }
}
