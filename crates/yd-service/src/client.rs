//! Клиент контрольного API (используется `yd-mcp` и `yd-cli`).

use crate::control::ControlInfo;
use crate::dto::*;
use crate::error::ControlError;
use serde::de::DeserializeOwned;
use std::path::Path;
use std::time::Duration;
use yd_api::netcheck::ConnectionInfo;

/// Клиент loopback-API, который держит GUI-процесс.
#[derive(Clone)]
pub struct ControlClient {
    base: String,
    token: String,
    http: reqwest::Client,
}

impl ControlClient {
    pub fn new(base: impl Into<String>, token: impl Into<String>) -> Self {
        Self {
            base: base.into().trim_end_matches('/').to_string(),
            token: token.into(),
            http: reqwest::Client::new(),
        }
    }

    /// Клиент по данным `control.json`.
    pub fn from_info(info: &ControlInfo) -> Self {
        Self::new(
            format!("http://127.0.0.1:{}", info.port),
            info.token.clone(),
        )
    }

    /// Найти запущенное приложение по файлу `control.json`.
    pub fn discover(control_json: &Path) -> Result<Self, ControlError> {
        let info = crate::control::read_control_info(control_json)
            .ok_or_else(|| ControlError::NotRunning(control_json.display().to_string()))?;
        Ok(Self::from_info(&info))
    }

    fn req(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        self.http
            .request(method, format!("{}{}", self.base, path))
            .bearer_auth(&self.token)
    }

    async fn parse<T: DeserializeOwned>(resp: reqwest::Response) -> Result<T, ControlError> {
        let status = resp.status();
        let bytes = resp.bytes().await?;
        if status.is_success() {
            serde_json::from_slice(&bytes).map_err(|e| ControlError::Decode(format!("{e}")))
        } else {
            Err(ControlError::Api {
                status: status.as_u16(),
                body: String::from_utf8_lossy(&bytes).into_owned(),
            })
        }
    }

    pub async fn status(&self) -> Result<StatusResponse, ControlError> {
        let resp = self
            .req(reqwest::Method::GET, "/api/v1/status")
            .send()
            .await?;
        Self::parse(resp).await
    }

    pub async fn list_tasks(&self) -> Result<Vec<yd_core::Task>, ControlError> {
        let resp = self
            .req(reqwest::Method::GET, "/api/v1/tasks")
            .send()
            .await?;
        Self::parse(resp).await
    }

    pub async fn get_task(&self, task_id: &str) -> Result<TaskDetail, ControlError> {
        self.get_task_page(task_id, false, 0, 0).await
    }

    /// Деталь задачи окном: `limit == 0` — весь список; `only_failed` — только
    /// проблемные файлы (ошибки/пропущенные).
    pub async fn get_task_page(
        &self,
        task_id: &str,
        only_failed: bool,
        offset: u32,
        limit: u32,
    ) -> Result<TaskDetail, ControlError> {
        let mut url = format!("/api/v1/tasks/{task_id}");
        let mut q: Vec<String> = Vec::new();
        if only_failed {
            q.push("only_failed=true".to_string());
        }
        // Передаём окно всегда явно: API по умолчанию отдаёт только 100 файлов,
        // а `limit=0` здесь означает «весь список» (например, для get_task).
        q.push(format!("offset={offset}"));
        q.push(format!("limit={limit}"));
        if !q.is_empty() {
            url.push('?');
            url.push_str(&q.join("&"));
        }
        let resp = self.req(reqwest::Method::GET, &url).send().await?;
        Self::parse(resp).await
    }

    pub async fn add_download(
        &self,
        body: &CreateDownloadRequest,
    ) -> Result<TaskAccepted, ControlError> {
        let resp = self
            .req(reqwest::Method::POST, "/api/v1/downloads")
            .json(body)
            .send()
            .await?;
        Self::parse(resp).await
    }

    pub async fn add_upload(
        &self,
        body: &CreateUploadRequest,
    ) -> Result<TaskAccepted, ControlError> {
        let resp = self
            .req(reqwest::Method::POST, "/api/v1/uploads")
            .json(body)
            .send()
            .await?;
        Self::parse(resp).await
    }

    pub async fn pause_task(&self, task_id: &str) -> Result<(), ControlError> {
        self.action(task_id, "pause").await
    }

    pub async fn resume_task(&self, task_id: &str) -> Result<(), ControlError> {
        self.action(task_id, "resume").await
    }

    pub async fn cancel_task(&self, task_id: &str) -> Result<(), ControlError> {
        self.action(task_id, "cancel").await
    }

    pub async fn verify_task(&self, task_id: &str) -> Result<(), ControlError> {
        self.action(task_id, "verify").await
    }

    /// Снимок очереди задач.
    pub async fn queue(&self) -> Result<QueueStatus, ControlError> {
        let resp = self
            .req(reqwest::Method::GET, "/api/v1/queue")
            .send()
            .await?;
        Self::parse(resp).await
    }

    /// Перенести ожидающую задачу в начало очереди.
    pub async fn promote_task(&self, task_id: &str) -> Result<(), ControlError> {
        self.action(task_id, "promote").await
    }

    /// Запустить ожидающую задачу сейчас (при необходимости приостановив
    /// активную `preempt_task_id` или последнюю получившую слот).
    pub async fn start_now_task(
        &self,
        task_id: &str,
        preempt_task_id: Option<String>,
    ) -> Result<StartNowResponse, ControlError> {
        let resp = self
            .req(
                reqwest::Method::POST,
                &format!("/api/v1/tasks/{task_id}/start-now"),
            )
            .json(&StartNowRequest { preempt_task_id })
            .send()
            .await?;
        Self::parse(resp).await
    }

    /// Поставить на паузу все активные и ожидающие задачи.
    pub async fn pause_all(&self) -> Result<QueueActionResponse, ControlError> {
        let resp = self
            .req(reqwest::Method::POST, "/api/v1/queue/pause-all")
            .send()
            .await?;
        Self::parse(resp).await
    }

    /// Продолжить все задачи на паузе.
    pub async fn resume_all(&self) -> Result<QueueActionResponse, ControlError> {
        let resp = self
            .req(reqwest::Method::POST, "/api/v1/queue/resume-all")
            .send()
            .await?;
        Self::parse(resp).await
    }

    /// Проверить публичную ссылку задачи на новые файлы (обход может идти
    /// долго на больших папках — таймаут запроса увеличен до часа).
    pub async fn rescan_task(&self, task_id: &str) -> Result<RescanResponse, ControlError> {
        let resp = self
            .req(
                reqwest::Method::POST,
                &format!("/api/v1/tasks/{task_id}/rescan"),
            )
            .timeout(Duration::from_secs(3600))
            .send()
            .await?;
        Self::parse(resp).await
    }

    /// Включить/выключить автопроверку новых файлов у задачи скачивания по
    /// публичной ссылке (`interval_minutes`: 1..=1440; `None` — оставить текущий).
    pub async fn set_auto_rescan(
        &self,
        task_id: &str,
        enabled: bool,
        interval_minutes: Option<u32>,
    ) -> Result<yd_core::Task, ControlError> {
        let resp = self
            .req(
                reqwest::Method::POST,
                &format!("/api/v1/tasks/{task_id}/auto-rescan"),
            )
            .json(&AutoRescanRequest {
                enabled,
                interval_minutes,
            })
            .send()
            .await?;
        Self::parse(resp).await
    }

    async fn action(&self, task_id: &str, action: &str) -> Result<(), ControlError> {
        let resp = self
            .req(
                reqwest::Method::POST,
                &format!("/api/v1/tasks/{task_id}/{action}"),
            )
            .send()
            .await?;
        if resp.status().is_success() {
            Ok(())
        } else {
            let status = resp.status().as_u16();
            let body = resp.text().await.unwrap_or_default();
            Err(ControlError::Api { status, body })
        }
    }

    /// Опубликовать выгруженную задачу (получить публичные ссылки).
    pub async fn publish_task(&self, task_id: &str) -> Result<PublishResponse, ControlError> {
        let resp = self
            .req(
                reqwest::Method::POST,
                &format!("/api/v1/tasks/{task_id}/publish"),
            )
            .send()
            .await?;
        Self::parse(resp).await
    }

    /// Закрыть публичный доступ к выгруженной задаче.
    pub async fn unpublish_task(&self, task_id: &str) -> Result<(), ControlError> {
        let resp = self
            .req(
                reqwest::Method::DELETE,
                &format!("/api/v1/tasks/{task_id}/publish"),
            )
            .send()
            .await?;
        if resp.status().is_success() {
            Ok(())
        } else {
            let status = resp.status().as_u16();
            let body = resp.text().await.unwrap_or_default();
            Err(ControlError::Api { status, body })
        }
    }

    /// Переименовать задачу (`None`/пусто — вернуть название по умолчанию).
    pub async fn rename_task(
        &self,
        task_id: &str,
        title: Option<String>,
    ) -> Result<TaskDetail, ControlError> {
        let resp = self
            .req(
                reqwest::Method::PATCH,
                &format!("/api/v1/tasks/{task_id}/title"),
            )
            .json(&RenameTaskRequest { title })
            .send()
            .await?;
        Self::parse(resp).await
    }

    pub async fn get_settings(&self) -> Result<SettingsResponse, ControlError> {
        let resp = self
            .req(reqwest::Method::GET, "/api/v1/settings")
            .send()
            .await?;
        Self::parse(resp).await
    }

    pub async fn patch_settings(
        &self,
        patch: &SettingsPatch,
    ) -> Result<SettingsResponse, ControlError> {
        let resp = self
            .req(reqwest::Method::PATCH, "/api/v1/settings")
            .json(patch)
            .send()
            .await?;
        Self::parse(resp).await
    }

    /// Аккаунт Яндекс.Диска: подключён ли и его данные.
    pub async fn account(&self) -> Result<AccountResponse, ControlError> {
        let resp = self
            .req(reqwest::Method::GET, "/api/v1/account")
            .send()
            .await?;
        Self::parse(resp).await
    }

    /// Подключить аккаунт по OAuth-токену (проверяется на стороне приложения).
    pub async fn set_token(&self, token: &str) -> Result<AccountResponse, ControlError> {
        let resp = self
            .req(reqwest::Method::POST, "/api/v1/account/token")
            .json(&SetTokenRequest {
                token: token.to_string(),
            })
            .send()
            .await?;
        Self::parse(resp).await
    }

    /// Отключить аккаунт (удалить токен).
    /// Создать папку на своём Диске.
    pub async fn create_remote_folder(&self, path: &str) -> Result<(), ControlError> {
        let resp = self
            .req(reqwest::Method::PUT, "/api/v1/remote")
            .json(&CreateFolderRequest {
                path: path.to_string(),
            })
            .send()
            .await?;
        if resp.status().is_success() {
            Ok(())
        } else {
            let status = resp.status().as_u16();
            let body = resp.text().await.unwrap_or_default();
            Err(ControlError::Api { status, body })
        }
    }

    /// Отметить файлы задачи скачивания как «не скачивать» / вернуть обратно.
    pub async fn set_files_skipped(
        &self,
        id: &str,
        indices: &[u32],
        skipped: bool,
    ) -> Result<(), ControlError> {
        let resp = self
            .req(
                reqwest::Method::POST,
                &format!("/api/v1/tasks/{id}/files/skip"),
            )
            .json(&SkipFilesRequest {
                indices: indices.to_vec(),
                skipped,
            })
            .send()
            .await?;
        if resp.status().is_success() {
            Ok(())
        } else {
            let status = resp.status().as_u16();
            let body = resp.text().await.unwrap_or_default();
            Err(ControlError::Api { status, body })
        }
    }

    /// Сохранённые публичные ссылки задачи (после перезапуска).
    pub async fn stored_links(&self, id: &str) -> Result<Vec<PublicLink>, ControlError> {
        let resp = self
            .req(reqwest::Method::GET, &format!("/api/v1/tasks/{id}/publish"))
            .send()
            .await?;
        let r: PublishResponse = Self::parse(resp).await?;
        Ok(r.links)
    }

    /// Начать вход по коду (device flow).
    pub async fn device_start(&self) -> Result<DeviceState, ControlError> {
        let resp = self
            .req(reqwest::Method::POST, "/api/v1/account/device")
            .send()
            .await?;
        Self::parse(resp).await
    }

    /// Текущее состояние входа по коду.
    pub async fn device_status(&self) -> Result<DeviceState, ControlError> {
        let resp = self
            .req(reqwest::Method::GET, "/api/v1/account/device")
            .send()
            .await?;
        Self::parse(resp).await
    }

    pub async fn logout(&self) -> Result<AccountResponse, ControlError> {
        let resp = self
            .req(reqwest::Method::DELETE, "/api/v1/account")
            .send()
            .await?;
        Self::parse(resp).await
    }

    /// Содержимое папки на своём Диске.
    pub async fn list_remote(
        &self,
        path: &str,
        limit: u32,
        offset: u32,
    ) -> Result<yd_api::PublicMeta, ControlError> {
        let resp = self
            .req(reqwest::Method::GET, "/api/v1/remote")
            .query(&[
                ("path", path.to_string()),
                ("limit", limit.to_string()),
                ("offset", offset.to_string()),
            ])
            .send()
            .await?;
        Self::parse(resp).await
    }

    /// Из какой страны/через какой IP видно подключение (VPN или напрямую).
    pub async fn connection_info(&self) -> Result<ConnectionInfo, ControlError> {
        let resp = self
            .req(reqwest::Method::GET, "/api/v1/connection")
            .send()
            .await?;
        Self::parse(resp).await
    }

    /// Проверить наличие новой версии на GitHub Releases.
    pub async fn check_updates(&self) -> Result<UpdateStatus, ControlError> {
        let resp = self
            .req(reqwest::Method::GET, "/api/v1/updates")
            .send()
            .await?;
        Self::parse(resp).await
    }

    pub async fn remove_task(&self, task_id: &str) -> Result<(), ControlError> {
        let resp = self
            .req(reqwest::Method::DELETE, &format!("/api/v1/tasks/{task_id}"))
            .send()
            .await?;
        if resp.status().is_success() {
            Ok(())
        } else {
            let status = resp.status().as_u16();
            let body = resp.text().await.unwrap_or_default();
            Err(ControlError::Api { status, body })
        }
    }
}
