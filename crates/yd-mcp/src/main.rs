//! `yadirust-mcp` — MCP-сервер (stdio), тонкий мост к контрольному API
//! запущенного GUI (`yadirust.exe`).
//!
//! Инструменты v1: yd_list_tasks, yd_get_task, yd_add_download, yd_add_upload,
//! yd_pause_task, yd_resume_task, yd_cancel_task, yd_verify_task,
//! yd_remove_task, yd_get_account, yd_list_remote, yd_get_status
//! (+ yd_get_settings, yd_get_connection, yd_check_updates).
//!
//! Подключение в MCP-хосте (Hermes / Claude Desktop):
//! `{"command": "yadirust-mcp.exe"}`.

use clap::Parser;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{ServerCapabilities, ServerConfig};
use rmcp::{ServerHandler, ServiceExt, schemars, tool, tool_handler, tool_router};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use yd_core::AppPaths;
use yd_service::{ControlClient, CreateDownloadRequest, CreateUploadRequest, ErrorEnvelope};

#[derive(Parser, Debug)]
#[command(
    name = "yadirust-mcp",
    version,
    about = "MCP-сервер для Yadirust (stdio)"
)]
struct Args {
    /// Путь к control.json запущенного приложения (по умолчанию в APPDATA).
    #[arg(long)]
    control_file: Option<PathBuf>,

    /// Показать подсказку по подключению и выйти.
    #[arg(long)]
    info: bool,
}

#[derive(Debug, Clone)]
struct YadiskMcp {
    control_json: PathBuf,
    #[allow(dead_code, reason = "поле читает макрос #[tool_handler]")]
    tool_router: ToolRouter<Self>,
}

fn mcp_err(e: impl std::fmt::Display) -> rmcp::ErrorData {
    rmcp::ErrorData::internal_error(e.to_string(), None)
}

fn to_json<T: Serialize>(v: &T) -> Result<String, rmcp::ErrorData> {
    serde_json::to_string_pretty(v).map_err(mcp_err)
}

impl YadiskMcp {
    fn new(control_json: PathBuf) -> Self {
        Self {
            control_json,
            tool_router: Self::tool_router(),
        }
    }

    fn client(&self) -> Result<ControlClient, rmcp::ErrorData> {
        ControlClient::discover(&self.control_json).map_err(|e| {
            let env = ErrorEnvelope::new(
                "not_running",
                format!("приложение Yadirust (yadirust.exe) не запущено или недоступно: {e}"),
            );
            mcp_err(serde_json::to_string(&env).unwrap_or_else(|_| e.to_string()))
        })
    }
}

// ---------- Параметры инструментов ----------

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct TaskIdParams {
    /// Идентификатор задачи.
    task_id: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct GetTaskParams {
    /// Идентификатор задачи.
    task_id: String,
    /// Только проблемные файлы (ошибка/пропуск).
    #[serde(default)]
    only_failed: bool,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct SkipFilesParams {
    /// Идентификатор задачи.
    task_id: String,
    /// Номера файлов задачи (idx из yd_get_task).
    indices: Vec<u32>,
    /// true — не скачивать; false — снова скачивать (только у неактивной задачи).
    skipped: bool,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct RenameTaskParams {
    /// Идентификатор задачи.
    task_id: String,
    /// Новое название (пустое — вернуть название по умолчанию).
    #[serde(default)]
    title: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct AddDownloadParams {
    /// Публичная ссылка Яндекс.Диска (disk.yandex.ru/d/…, yadi.sk/d/…).
    url: String,
    /// Папка, куда скачивать. Не указана — папка по умолчанию из настроек.
    #[serde(default)]
    dest_dir: Option<String>,
    /// Сколько файлов качать одновременно (1..128); не указано — из настроек.
    #[serde(default)]
    concurrency: Option<usize>,
    /// Проверять хэши после скачивания; не указано — из настроек.
    #[serde(default)]
    verify: Option<bool>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct AddUploadParams {
    /// Локальные файлы/папки для выгрузки на свой Диск.
    paths: Vec<String>,
    /// Папка на Диске (например `/backups`).
    dest_dir: String,
    /// Перезаписывать существующие файлы.
    #[serde(default)]
    overwrite: Option<bool>,
    /// Сколько файлов грузить одновременно.
    #[serde(default)]
    concurrency: Option<usize>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct ListRemoteParams {
    /// Путь на своём Диске (по умолчанию "/").
    #[serde(default)]
    path: Option<String>,
    /// Сколько элементов вернуть (по умолчанию 100, максимум 1000).
    #[serde(default)]
    limit: Option<u32>,
    /// Смещение для постраничного чтения.
    #[serde(default)]
    offset: Option<u32>,
}

#[tool_router]
impl YadiskMcp {
    /// Состояние приложения: версия, активные задачи, число одновременных загрузок и сведения о подключении — какой IP и страна видит Яндекс (включён ли VPN для трафика к Яндексу или он идёт напрямую).
    #[tool(name = "yd_get_status")]
    async fn yd_get_status(&self) -> Result<String, rmcp::ErrorData> {
        let c = self.client()?;
        let status = c.status().await.map_err(mcp_err)?;
        let connection = c.connection_info().await.ok();
        to_json(&serde_json::json!({
            "status": status,
            "connection": connection,
        }))
    }

    /// Список задач скачивания/выгрузки (id, статус, прогресс, папка).
    #[tool(name = "yd_list_tasks")]
    async fn yd_list_tasks(&self) -> Result<String, rmcp::ErrorData> {
        let c = self.client()?;
        let tasks = c.list_tasks().await.map_err(mcp_err)?;
        to_json(&tasks)
    }

    /// Подробности задачи: статус, прогресс, ошибка и список файлов (путь, размер, готово байт, статус, ошибка).
    #[tool(name = "yd_get_task")]
    async fn yd_get_task(
        &self,
        Parameters(GetTaskParams {
            task_id,
            only_failed,
        }): Parameters<GetTaskParams>,
    ) -> Result<String, rmcp::ErrorData> {
        let c = self.client()?;
        let mut d = c.get_task(&task_id).await.map_err(mcp_err)?;
        if only_failed {
            d.files.retain(|f| {
                matches!(
                    f.status,
                    yd_core::FileStatus::Failed | yd_core::FileStatus::Skipped
                )
            });
        }
        to_json(&d)
    }

    /// Начать скачивание публичной ссылки Яндекс.Диска. Возвращает task_id; прогресс — через yd_get_task.
    #[tool(name = "yd_add_download")]
    async fn yd_add_download(
        &self,
        Parameters(p): Parameters<AddDownloadParams>,
    ) -> Result<String, rmcp::ErrorData> {
        let c = self.client()?;
        let accepted = c
            .add_download(&CreateDownloadRequest {
                url: p.url,
                dest_dir: p.dest_dir.map(PathBuf::from),
                concurrency: p.concurrency,
                verify: p.verify,
            })
            .await
            .map_err(mcp_err)?;
        to_json(&accepted)
    }

    /// Выгрузить локальные файлы/папки на свой Диск (нужен OAuth-токен аккаунта).
    #[tool(name = "yd_add_upload")]
    async fn yd_add_upload(
        &self,
        Parameters(p): Parameters<AddUploadParams>,
    ) -> Result<String, rmcp::ErrorData> {
        let c = self.client()?;
        let accepted = c
            .add_upload(&CreateUploadRequest {
                paths: p.paths.into_iter().map(PathBuf::from).collect(),
                dest_dir: p.dest_dir,
                overwrite: p.overwrite,
                concurrency: p.concurrency,
            })
            .await
            .map_err(mcp_err)?;
        to_json(&accepted)
    }

    /// Поставить задачу на паузу (in-flight запросы прерываются, .part сохраняется).
    /// Переименовать задачу (пустое название — вернуть название по умолчанию).
    #[tool(name = "yd_rename_task")]
    async fn yd_rename_task(
        &self,
        Parameters(RenameTaskParams { task_id, title }): Parameters<RenameTaskParams>,
    ) -> Result<String, rmcp::ErrorData> {
        let c = self.client()?;
        let t = if title.trim().is_empty() {
            None
        } else {
            Some(title)
        };
        let d = c.rename_task(&task_id, t).await.map_err(mcp_err)?;
        to_json(&d.task)
    }

    #[tool(name = "yd_pause_task")]
    async fn yd_pause_task(
        &self,
        Parameters(TaskIdParams { task_id }): Parameters<TaskIdParams>,
    ) -> Result<String, rmcp::ErrorData> {
        let c = self.client()?;
        c.pause_task(&task_id).await.map_err(mcp_err)?;
        Ok(format!("Задача {task_id} поставлена на паузу."))
    }

    /// Продолжить задачу с паузы или после перезапуска (докачка с .part).
    #[tool(name = "yd_resume_task")]
    async fn yd_resume_task(
        &self,
        Parameters(TaskIdParams { task_id }): Parameters<TaskIdParams>,
    ) -> Result<String, rmcp::ErrorData> {
        let c = self.client()?;
        c.resume_task(&task_id).await.map_err(mcp_err)?;
        Ok(format!("Задача {task_id} продолжена."))
    }

    /// Отменить задачу.
    #[tool(name = "yd_cancel_task")]
    async fn yd_cancel_task(
        &self,
        Parameters(TaskIdParams { task_id }): Parameters<TaskIdParams>,
    ) -> Result<String, rmcp::ErrorData> {
        let c = self.client()?;
        c.cancel_task(&task_id).await.map_err(mcp_err)?;
        Ok(format!("Задача {task_id} отменена."))
    }

    /// Проверить хэши файлов задачи (verify-only, без сети). Результат — в yd_get_task (статус completed/failed и ошибки файлов).
    #[tool(name = "yd_verify_task")]
    async fn yd_verify_task(
        &self,
        Parameters(TaskIdParams { task_id }): Parameters<TaskIdParams>,
    ) -> Result<String, rmcp::ErrorData> {
        let c = self.client()?;
        c.verify_task(&task_id).await.map_err(mcp_err)?;
        Ok(format!("Проверка хэшей задачи {task_id} запущена."))
    }

    /// Отметить файлы задачи скачивания «не скачивать» (skipped=true) или вернуть их
    /// в очередь (skipped=false; для паузной/завершённой — потом resume). Скачанные не трогаются.
    #[tool(name = "yd_skip_files")]
    async fn yd_skip_files(
        &self,
        Parameters(p): Parameters<SkipFilesParams>,
    ) -> Result<String, rmcp::ErrorData> {
        let c = self.client()?;
        c.set_files_skipped(&p.task_id, &p.indices, p.skipped)
            .await
            .map_err(mcp_err)?;
        Ok(if p.skipped {
            format!(
                "Файлы {:?} задачи {} помечены «не скачивать».",
                p.indices, p.task_id
            )
        } else {
            format!(
                "Файлы {:?} задачи {} снова будут скачаны.",
                p.indices, p.task_id
            )
        })
    }

    /// Удалить задачу из списка (скачанные файлы на диске не трогаются).
    #[tool(name = "yd_remove_task")]
    async fn yd_remove_task(
        &self,
        Parameters(TaskIdParams { task_id }): Parameters<TaskIdParams>,
    ) -> Result<String, rmcp::ErrorData> {
        let c = self.client()?;
        c.remove_task(&task_id).await.map_err(mcp_err)?;
        Ok(format!("Задача {task_id} удалена из списка."))
    }

    /// Аккаунт Яндекс.Диска: подключён ли, логин, занято/всего места. Нужен OAuth-токен (вводится в «Настройках» GUI или `yadirust-cli login`).
    #[tool(name = "yd_get_account")]
    async fn yd_get_account(&self) -> Result<String, rmcp::ErrorData> {
        let c = self.client()?;
        let acc = c.account().await.map_err(mcp_err)?;
        to_json(&acc)
    }

    /// Список папки на своём Яндекс.Диске (нужен подключённый аккаунт): имя, тип, размер, md5.
    #[tool(name = "yd_list_remote")]
    async fn yd_list_remote(
        &self,
        Parameters(p): Parameters<ListRemoteParams>,
    ) -> Result<String, rmcp::ErrorData> {
        let c = self.client()?;
        let path = p.path.unwrap_or_else(|| "/".to_string());
        let meta = c
            .list_remote(&path, p.limit.unwrap_or(100), p.offset.unwrap_or(0))
            .await
            .map_err(mcp_err)?;
        to_json(&meta)
    }

    /// Настройки приложения: число одновременных загрузок, папка скачивания по умолчанию и др.
    #[tool(name = "yd_get_settings")]
    async fn yd_get_settings(&self) -> Result<String, rmcp::ErrorData> {
        let c = self.client()?;
        let s = c.get_settings().await.map_err(mcp_err)?;
        to_json(&s)
    }

    /// Проверить обновления программы на GitHub Releases: текущая версия, последний релиз, есть ли новая и ссылка на страницу релиза.
    #[tool(name = "yd_check_updates")]
    async fn yd_check_updates(&self) -> Result<String, rmcp::ErrorData> {
        let c = self.client()?;
        let u = c.check_updates().await.map_err(mcp_err)?;
        to_json(&u)
    }

    /// Проверка подключения «глазами Яндекса»: IP, страна, город, провайдер — видно, включён ли VPN для трафика к Яндексу или он идёт напрямую.
    #[tool(name = "yd_get_connection")]
    async fn yd_get_connection(&self) -> Result<String, rmcp::ErrorData> {
        let c = self.client()?;
        let info = c.connection_info().await.map_err(mcp_err)?;
        to_json(&info)
    }
}

#[tool_handler]
impl ServerHandler for YadiskMcp {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(rmcp::model::Implementation::new(
                "yadirust-mcp",
                env!("CARGO_PKG_VERSION"),
            ))
            .with_instructions(
            "Yadirust: скачивание публичных ссылок Яндекс.Диска и Облака Mail.ru (докачка, пауза, verify-only) и выгрузка на свой Диск. \
             Приложение должно быть запущено (yadirust.exe). Начни с yd_get_status, затем yd_add_download и опрашивай yd_get_task.",
        )
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    let control_file = args
        .control_file
        .unwrap_or_else(|| AppPaths::resolve().control_json());

    if args.info {
        println!("MCP-сервер Yadirust (stdio).");
        println!("control.json: {}", control_file.display());
        println!("Подключение в MCP-хосте: {{\"command\": \"<путь>\\\\yadirust-mcp.exe\"}}");
        return Ok(());
    }

    // Логи — только в stderr (stdout занят протоколом MCP).
    let _ = tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .try_init();

    let server = YadiskMcp::new(control_file);
    let service = server
        .serve(rmcp::transport::stdio())
        .await
        .map_err(|e| anyhow::anyhow!("не удалось запустить MCP stdio: {e}"))?;
    service.waiting().await?;
    Ok(())
}
