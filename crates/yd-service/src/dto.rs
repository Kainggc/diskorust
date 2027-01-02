//! DTO контрольного API (общие для сервера и клиента).

/// Размер окна файлов `yd_get_task`/`GET /tasks/{id}` по умолчанию (100).
/// Поле `limit = 0` в запросе — явно весь список (для небольших задач).
pub const DEFAULT_TASK_FILES_LIMIT: u32 = 100;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use yd_api::netcheck::ConnectionInfo;
use yd_core::{AppSettings, ByteFormat, Task, TaskId, ThemePreference};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CreateDownloadRequest {
    /// Публичная ссылка Яндекс.Диска (или сам public_key).
    pub url: String,
    /// Куда скачивать; `None` — папка по умолчанию из настроек
    /// (`AppSettings::default_download_dir`).
    #[serde(default)]
    pub dest_dir: Option<PathBuf>,
    /// Сколько файлов одновременно; `None` — глобальная настройка.
    #[serde(default)]
    pub concurrency: Option<usize>,
    /// Проверять хэши после скачивания; `None` — глобальная настройка.
    #[serde(default)]
    pub verify: Option<bool>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CreateUploadRequest {
    pub paths: Vec<PathBuf>,
    /// Папка на Диске (например `/backups`).
    pub dest_dir: String,
    #[serde(default)]
    pub overwrite: Option<bool>,
    #[serde(default)]
    pub concurrency: Option<usize>,
}

/// Публичная ссылка на ресурс своего Диска.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PublicLink {
    /// Путь на Диске, например `/backups/ролик`.
    pub path: String,
    /// Публичная ссылка вида `https://yadi.sk/d/…`.
    pub url: String,
    #[serde(default)]
    pub public_key: Option<String>,
}

/// Состояние входа по коду (device flow) для `POST/GET /api/v1/account/device`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DeviceState {
    /// `idle` | `pending` | `done` | `error`.
    pub state: String,
    /// Код, который пользователь вводит на странице Яндекса.
    #[serde(default)]
    pub user_code: Option<String>,
    /// Страница ввода кода (`https://oauth.yandex.ru/device`).
    #[serde(default)]
    pub verification_url: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
}

impl Default for DeviceState {
    fn default() -> Self {
        Self {
            state: "idle".to_string(),
            user_code: None,
            verification_url: None,
            message: None,
        }
    }
}

/// Ответ `POST /api/v1/tasks/{id}/publish`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PublishResponse {
    pub links: Vec<PublicLink>,
}

/// Частичное обновление настроек (`PATCH /api/v1/settings`).
/// `None` — поле не менять.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SettingsPatch {
    #[serde(default)]
    pub concurrency: Option<usize>,
    /// Максимум одновременно активных задач (1–8).
    #[serde(default)]
    pub max_active_tasks: Option<usize>,
    #[serde(default)]
    pub verify_after_download: Option<bool>,
    #[serde(default)]
    pub keep_part_on_cancel: Option<bool>,
    #[serde(default)]
    pub preserve_root_folder: Option<bool>,
    #[serde(default)]
    pub overwrite_uploads: Option<bool>,
    /// Показывать зону drag-n-drop в левой панели (выгрузка на Яндекс.Диск).
    #[serde(default)]
    pub show_drop_zone: Option<bool>,
    #[serde(default)]
    pub default_dest_dir: Option<PathBuf>,
    #[serde(default)]
    pub total_format: Option<ByteFormat>,
    #[serde(default)]
    pub files_format: Option<ByteFormat>,
    /// Тема оформления: `light` или `dark`.
    #[serde(default)]
    pub theme: Option<ThemePreference>,
    #[serde(default)]
    pub log_open: Option<bool>,
    /// ClientID приложения Яндекс OAuth (device flow); пустая строка — очистить.
    #[serde(default)]
    pub oauth_client_id: Option<String>,
    /// Секрет приложения Яндекс OAuth (device flow); пустая строка — очистить.
    #[serde(default)]
    pub oauth_client_secret: Option<String>,
    /// API-ключ Google Диска (для публичных ссылок drive.google.com); пустая
    /// строка — очистить. Хранится в диспетчере учётных данных Windows, в
    /// state.db и ответы API не попадает.
    #[serde(default)]
    pub google_api_key: Option<String>,
    /// Проверять обновления на GitHub при запуске программы.
    #[serde(default)]
    pub check_updates_on_start: Option<bool>,
    /// Разрешить гео-проверку подключения через ipwho.is (IP уходит третьей
    /// стороне); по умолчанию выкл.
    #[serde(default)]
    pub netcheck_external_geo: Option<bool>,
    /// Включить MCP-сервер (по умолчанию выкл.).
    #[serde(default)]
    pub mcp_enabled: Option<bool>,
    /// Разрешить MCP изменяющие инструменты (режим `--allow-write`).
    #[serde(default)]
    pub mcp_allow_write: Option<bool>,
    /// Дополнительные локальные папки, разрешённые MCP (полный список).
    #[serde(default)]
    pub mcp_allowed_paths: Option<Vec<PathBuf>>,
    /// Разрешить MCP любые локальные папки.
    #[serde(default)]
    pub mcp_allow_all_paths: Option<bool>,
    /// Звуковое уведомление при успешном завершении задачи.
    #[serde(default)]
    pub notify_sound_complete: Option<bool>,
    /// Звуковое уведомление при ошибке задачи.
    #[serde(default)]
    pub notify_sound_error: Option<bool>,
    /// Совместимость: старый общий флаг звука (включает/выключает оба).
    #[serde(default)]
    pub notify_sound: Option<bool>,
    /// Свой файл звука (WAV/MP3/OGG/FLAC/M4A/AAC) при завершении задачи;
    /// пустой путь — системный звук.
    #[serde(default)]
    pub notify_sound_file_complete: Option<PathBuf>,
    /// Свой файл звука (WAV/MP3/OGG/FLAC/M4A/AAC) при ошибке задачи;
    /// пустой путь — системный звук.
    #[serde(default)]
    pub notify_sound_file_error: Option<PathBuf>,
    /// Режим конфиденциальности для скриншотов.
    #[serde(default)]
    pub privacy_mode: Option<bool>,
    /// Показывать IP в полоске подключения.
    #[serde(default)]
    pub show_ip: Option<bool>,
    /// Общий лимит скорости, КБ/с (0 — без ограничения).
    #[serde(default)]
    pub speed_limit_kbps: Option<u32>,
    /// Запоминаемая ширина/высота окна и размеры панелей (px).
    #[serde(default)]
    pub ui_window_width: Option<u32>,
    #[serde(default)]
    pub ui_window_height: Option<u32>,
    #[serde(default)]
    pub ui_left_panel_width: Option<u32>,
    #[serde(default)]
    pub ui_log_height: Option<u32>,
}

/// Тело `PATCH /api/v1/tasks/{id}/title`: новое название задачи (`null` или
/// пустая строка — вернуть название по умолчанию).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RenameTaskRequest {
    #[serde(default)]
    pub title: Option<String>,
}

/// Ответ на проверку публичной ссылки задачи на новые файлы.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct RescanResponse {
    /// Сколько новых файлов добавлено в задачу.
    pub added_files: u32,
    /// Всего файлов в задаче после проверки (включая пропущенные).
    pub total_files: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TaskAccepted {
    pub task_id: TaskId,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StatusResponse {
    pub app_version: String,
    pub api_version: u32,
    pub pid: u32,
    pub concurrency: usize,
    pub active_tasks: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TaskDetail {
    pub task: Task,
    /// Файлы задачи: всё окно `offset..offset+limit` (для `only_failed` — из
    /// отфильтрованного списка). Без параметров `offset`/`limit` — весь список.
    pub files: Vec<yd_core::FileEntry>,
    /// Сколько всего файлов подходит под фильтр (для окна — «показаны X из total»).
    #[serde(default)]
    pub total: u32,
    /// Смещение окна (0 — с начала).
    #[serde(default)]
    pub offset: u32,
    /// Размер окна (0 — не ограничено/весь список).
    #[serde(default)]
    pub limit: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OkResponse {
    pub ok: bool,
}

/// Очередь задач: лимит, активные (в порядке получения слота) и ожидающие
/// (в порядке запуска; первая — следующая).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct QueueStatus {
    pub limit: usize,
    pub active: Vec<String>,
    pub waiting: Vec<String>,
}

/// Запрос `POST /api/v1/tasks/{id}/start-now`: какую активную задачу
/// приостановить, чтобы запустить выбранную немедленно (`None` — последнюю
/// получившую слот).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct StartNowRequest {
    #[serde(default)]
    pub preempt_task_id: Option<String>,
}

/// Ответ `POST /api/v1/tasks/{id}/start-now`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct StartNowResponse {
    /// id приостановленной активной задачи; `None` — слот был свободен.
    #[serde(default)]
    pub preempted_task_id: Option<String>,
}

/// Ответ `POST /api/v1/queue/pause-all` и `/resume-all`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct QueueActionResponse {
    pub affected: u32,
}

/// Запрос `POST /api/v1/tasks/{id}/auto-rescan`: включить/выключить
/// автопроверку новых файлов и задать интервал в минутах.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AutoRescanRequest {
    pub enabled: bool,
    /// 1..=1440; если не передано — оставить текущий интервал задачи.
    #[serde(default)]
    pub interval_minutes: Option<u32>,
}

impl OkResponse {
    pub fn new() -> Self {
        Self { ok: true }
    }
}

impl Default for OkResponse {
    fn default() -> Self {
        Self::new()
    }
}

/// Ответ `GET /api/v1/settings`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SettingsResponse {
    /// Настройки; секрет OAuth-приложения (`oauth_client_secret`) через API
    /// НЕ отдаётся — всегда `None`, признак заданности в `oauth_client_secret_set`.
    pub settings: AppSettings,
    /// Действующая папка скачивания по умолчанию (с учётом «Загрузки\\Diskorust»).
    pub default_dest_dir: PathBuf,
    /// Задан ли секрет OAuth-приложения (само значение наружу не уходит —
    /// ни в loopback API, ни в MCP-инструмент `yd_get_settings`).
    #[serde(default)]
    pub oauth_client_secret_set: bool,
    /// Задан ли API-ключ Google Диска (само значение наружу не уходит).
    #[serde(default)]
    pub google_api_key_set: bool,
}

/// Результат проверки обновлений (`GET /api/v1/updates`).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct UpdateStatus {
    /// Текущая версия программы.
    pub current: String,
    /// Версия последнего релиза на GitHub (без ведущей `v`).
    pub latest: String,
    /// Есть ли более новый релиз.
    pub has_update: bool,
    /// Страница релиза на GitHub.
    pub url: String,
    /// Описание изменений релиза.
    pub notes: String,
    /// Дата публикации релиза.
    #[serde(default)]
    pub published_at: Option<String>,
    /// Когда выполнена проверка (мс Unix).
    pub checked_at: i64,
    /// Имена приложенных к релизу файлов.
    #[serde(default)]
    pub assets: Vec<String>,
}

/// Ответ `GET /api/v1/connection` — из какой страны и через какой IP
/// приложение видит интернет (понятно, включён ли VPN).
pub type ConnectionResponse = ConnectionInfo;

/// Ответ `GET/POST/DELETE /api/v1/account`: подключён ли аккаунт Яндекс.Диска.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AccountResponse {
    /// Токен сохранён и (при успешной/временной ошибке проверки) не отклонён
    /// Яндексом. При 401/403 от Яндекса — false (нужно переподключить токен).
    pub connected: bool,
    /// В программе (память/диспетчер учётных данных Windows) сохранён токен.
    #[serde(default)]
    pub token_present: bool,
    /// Данные аккаунта (`GET /v1/disk`), если подключён и проверка удалась.
    #[serde(default)]
    pub account: Option<yd_api::DiskInfo>,
    /// Яндекс отклонил токен (401/403): `connected = false`, токен не удалён.
    #[serde(default)]
    pub auth_error: bool,
    /// Ошибка проверки аккаунта, если она не удалась (сеть, 429, 5xx и т.п.):
    /// `connected`/`token_present` при этом остаются true, `account = None`.
    #[serde(default)]
    pub error: Option<String>,
}

/// Тело `POST /api/v1/tasks/{id}/files/skip`: отметить файлы скачивания
/// «не скачивать» (`skipped: true`) или вернуть в очередь (`skipped: false`).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SkipFilesRequest {
    /// Индексы файлов задачи (`idx`).
    pub indices: Vec<u32>,
    /// `true` — не скачивать, `false` — скачивать.
    pub skipped: bool,
}

/// Тело `PUT /api/v1/remote`: создать папку на своём Диске.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CreateFolderRequest {
    /// Путь новой папки на Диске (например `/backups/2026`).
    pub path: String,
}

/// Тело `POST /api/v1/account/token`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SetTokenRequest {
    /// OAuth-токен Яндекс.Диска (право «Доступ к Диску»).
    pub token: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ErrorEnvelope {
    pub error: ErrorDetail,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ErrorDetail {
    pub code: String,
    pub message: String,
}

impl ErrorEnvelope {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            error: ErrorDetail {
                code: code.into(),
                message: message.into(),
            },
        }
    }
}
