//! `AppService` — фасад приложения. Владелец: GUI-процесс (`yd-app`).
//!
//! Держит `Store`, `Engine` и настройки; даёт методы для GUI и для
//! контрольного HTTP-API (`server.rs`). Все действия — через движок.

use crate::account::TokenMeta;
use crate::control::API_VERSION;
use crate::dto::*;
use crate::server::ControlServer;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use yd_api::netcheck::ConnectionInfo;
use yd_api::{ApiError, DiskClient, DiskInfo, GoogleDriveClient, MailRuClient, PublicMeta};
use yd_core::{
    AppPaths, AppSettings, CoreError, CoreResult, FileStatus, Store, Task, TaskId, TaskOptions,
};
use yd_engine::{Command, Engine, EngineConfig};

const SETTINGS_KEY: &str = "app_settings";
/// Допустимый диапазон пула воркеров.
pub const MAX_CONCURRENCY: usize = 128;

/// Как часто проверять необходимость обновления OAuth-токена (секунды).
const TOKEN_REFRESH_CHECK_INTERVAL: Duration = Duration::from_secs(6 * 3600);
/// Как часто планировщик проверяет, не пора ли запустить автопроверку ссылки.
const AUTO_RESCAN_SCHEDULER_TICK: Duration = Duration::from_secs(5);
/// Обновлять access-токен заранее, если до истечения осталось меньше недели.
const TOKEN_REFRESH_MARGIN_SECS: u64 = 7 * 24 * 3600;
/// Яндекс рекомендует обновлять долгоживущие токены раз в три месяца;
/// обновляем чуть раньше — через 80 дней после получения/обновления.
const TOKEN_REFRESH_MAX_AGE_SECS: u64 = 80 * 24 * 3600;

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Пора ли обновлять access-токен по refresh-токену: осталось меньше недели
/// до `expires_at` или прошло 80 дней с последнего обновления.
fn token_needs_refresh(meta: &TokenMeta, now: u64) -> bool {
    match (&meta.refresh_token, meta.expires_at, meta.refreshed_at) {
        (None, _, _) => false,
        (Some(_), None, None) => true,
        (Some(_), expires_at, refreshed_at) => {
            let near_expiry =
                expires_at.is_some_and(|e| now.saturating_add(TOKEN_REFRESH_MARGIN_SECS) >= e);
            let old =
                refreshed_at.is_some_and(|r| now >= r.saturating_add(TOKEN_REFRESH_MAX_AGE_SECS));
            near_expiry || old
        }
    }
}

pub struct AppService {
    paths: AppPaths,
    store: Arc<Store>,
    engine: Arc<Engine>,
    /// Тот же клиент, что в движке (общий токен через Arc<RwLock>).
    api: DiskClient,
    settings: RwLock<AppSettings>,
    /// Сохранять ли токен в диспетчер учётных данных (в тестах — нет).
    persist_token: bool,
    /// Состояние входа по коду (device flow).
    device: Arc<RwLock<DeviceState>>,
    /// Базовый адрес GitHub API для проверки обновлений (`None` — настоящий).
    update_base: RwLock<Option<String>>,
    /// Метаданные OAuth-токена: refresh-токен, срок жизни, время обновления.
    token_meta: RwLock<TokenMeta>,
    /// Сериализует фоновое обновление токена (несколько воркеров не должны
    /// одновременно менять refresh-токен).
    refresh_lock: tokio::sync::Mutex<()>,
}

impl AppService {
    /// Открыть хранилище, загрузить настройки, поднять движок и починить
    /// прерванные задачи (Running/Scanning → Paused, докачка из `.part`).
    pub fn new(paths: AppPaths) -> CoreResult<Arc<Self>> {
        Self::with_options(paths, None, true)
    }

    /// То же, но с переопределённым базовым адресом API Диска
    /// (`None` — настоящий `https://cloud-api.yandex.net`) и флагом
    /// `persist_token` (false — не трогать диспетчер учётных данных; тесты).
    pub fn with_options(
        paths: AppPaths,
        api_base: Option<String>,
        persist_token: bool,
    ) -> CoreResult<Arc<Self>> {
        paths.ensure_dirs()?;
        // Портативные файлы данных (state.db, control.json, logs) не получают
        // owner-only DACL: после переустановки Windows (новый SID) старую базу
        // должен открыть новый пользователь. Новые файлы наследуют права папки,
        // а старые приватные DACL от 0.9.x возвращаем к наследованию.
        let logs = paths.logs_dir();
        if logs.is_dir() {
            crate::file_acl::restore_inherited_acl(&logs);
            if let Ok(rd) = std::fs::read_dir(yd_core::fs_path(&logs)) {
                for e in rd.flatten() {
                    crate::file_acl::restore_inherited_acl(&e.path());
                }
            }
        }
        crate::file_acl::restore_inherited_acl(&paths.db_path());
        crate::file_acl::restore_inherited_acl(&paths.control_json());
        // state.db хранит настройки/историю задач; токен и Client secret — не в
        // базе, а в диспетчере учётных данных Windows.
        let mut store = Store::open(paths.db_path())?;
        // Схема настроек: если их записала более новая версия программы —
        // не загружаем (иначе старая версия молча потеряла бы новые поля
        // при первой же перезаписи настроек).
        let mut settings: AppSettings = match store.get_setting(SETTINGS_KEY)? {
            Some(raw) => match serde_json::from_str::<AppSettings>(&raw) {
                Ok(s) if s.schema_version > yd_core::settings::SETTINGS_SCHEMA_VERSION => {
                    return Err(CoreError::InvalidInput(format!(
                        "настройки сохранены более новой версией Diskorust (схема {}, поддерживается {}) — обновите программу",
                        s.schema_version,
                        yd_core::settings::SETTINGS_SCHEMA_VERSION
                    )));
                }
                Ok(s) => s,
                Err(_) => AppSettings::default(),
            },
            None => AppSettings::default(),
        };
        if persist_token {
            // Client secret OAuth-приложения хранится в диспетчере учётных
            // данных Windows (как токен). Старые базы держали его в настройках —
            // переносим в хранилище и стираем поле из state.db.
            let legacy = settings
                .oauth_client_secret
                .take()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty());
            let mut erase_legacy = legacy.is_some();
            match (crate::account::load_secret(), legacy) {
                (Some(sec), _) => settings.oauth_client_secret = Some(sec),
                (None, Some(sec)) => match crate::account::save_secret(&sec) {
                    Ok(()) => settings.oauth_client_secret = Some(sec),
                    Err(_) => {
                        // Не удалось записать в хранилище — оставляем в памяти и
                        // в базе до следующего запуска (не теряем секрет).
                        settings.oauth_client_secret = Some(sec);
                        erase_legacy = false;
                    }
                },
                (None, None) => {}
            }
            if erase_legacy {
                let json = serde_json::to_string(&settings)?;
                store.set_setting(SETTINGS_KEY, &json)?;
                // Старая запись с секретом могла остаться в освободившихся
                // страницах redb — переписываем файл базы без них.
                let _ = store.compact();
            }
        }
        let store = Arc::new(store);
        let api = match api_base {
            Some(b) => DiskClient::with_base(b, None),
            None => DiskClient::new(),
        };
        if persist_token && let Some(t) = crate::account::load_token() {
            api.set_token(Some(t));
        }
        let token_meta = if persist_token && api.has_token() {
            crate::account::load_token_meta().unwrap_or_default()
        } else {
            TokenMeta::default()
        };
        let google = GoogleDriveClient::new();
        if persist_token && let Some(key) = crate::account::load_google_api_key() {
            google.set_key(Some(key));
        }
        let engine = Arc::new(Engine::with_providers(
            store.clone(),
            api.clone(),
            MailRuClient::new(),
            google,
            EngineConfig::from(&settings),
        ));
        let recovered = engine.recover_on_startup()?;
        if recovered > 0 {
            tracing::info!("после перезапуска возвращено в паузу задач: {recovered}");
        }
        let svc = Arc::new(Self {
            paths,
            store,
            engine,
            api,
            settings: RwLock::new(settings),
            persist_token,
            device: Arc::new(RwLock::new(DeviceState::default())),
            update_base: RwLock::new(None),
            token_meta: RwLock::new(token_meta),
            refresh_lock: tokio::sync::Mutex::new(()),
        });
        if let Some(method) = svc.backfill_auth_method() {
            tracing::info!(
                method,
                "способ подключения определён по сохранённому токену"
            );
        }
        Ok(svc)
    }

    pub fn paths(&self) -> &AppPaths {
        &self.paths
    }

    pub fn store(&self) -> &Arc<Store> {
        &self.store
    }

    pub fn engine(&self) -> &Arc<Engine> {
        &self.engine
    }

    // ---------- Настройки ----------

    pub fn settings(&self) -> AppSettings {
        self.settings.read().expect("settings lock").clone()
    }

    /// Ответ для API: настройки + действующая папка скачивания по умолчанию.
    pub fn settings_response(&self) -> SettingsResponse {
        self.settings_view(self.settings())
    }

    /// Настройки для ответа API/MCP: секрет OAuth-приложения вырезается
    /// (наружу отдаётся только признак `oauth_client_secret_set`), чтобы
    /// `client_secret` не попадал в ответы loopback API и в контекст ИИ-агента.
    fn settings_view(&self, mut s: AppSettings) -> SettingsResponse {
        let default_dest_dir = s.default_download_dir();
        let secret_set = s
            .oauth_client_secret
            .as_deref()
            .map(|v| !v.trim().is_empty())
            .unwrap_or(false);
        let google_set = self.engine.google().has_key();
        s.oauth_client_secret = None;
        SettingsResponse {
            settings: s,
            default_dest_dir,
            oauth_client_secret_set: secret_set,
            google_api_key_set: google_set,
        }
    }

    /// Задан ли API-ключ Google Диска (без раскрытия значения).
    pub fn google_api_key_set(&self) -> bool {
        self.engine.google().has_key()
    }

    /// Применить частичное обновление настроек и сохранить в Store.
    pub fn update_settings(&self, patch: &SettingsPatch) -> CoreResult<SettingsResponse> {
        // Свои звуки уведомлений проверяем до любых изменений, чтобы при
        // ошибке настройки остались прежними.
        let check_sound = |p: &PathBuf, what: &str| -> CoreResult<Option<PathBuf>> {
            let raw = p.as_os_str().to_string_lossy();
            if raw.trim().is_empty() {
                return Ok(None);
            }
            if !p.is_absolute() {
                return Err(CoreError::InvalidInput(format!(
                    "{what}: нужен абсолютный путь: {}",
                    p.display()
                )));
            }
            if p.components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
            {
                return Err(CoreError::InvalidInput(format!(
                    "{what}: путь не должен содержать «..»: {}",
                    p.display()
                )));
            }
            let supported_ext = p.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                yd_core::settings::supported_notify_sound_extensions()
                    .iter()
                    .any(|ext| e.eq_ignore_ascii_case(ext))
            });
            if !supported_ext {
                let expected = if cfg!(target_os = "macos") {
                    "нужен файл WAV, MP3, OGG, FLAC, M4A, AAC, AIFF или CAF"
                } else {
                    "нужен файл WAV, MP3, OGG, FLAC, M4A или AAC"
                };
                return Err(CoreError::InvalidInput(format!("{what}: {expected}")));
            }
            let is_file = std::fs::metadata(yd_core::fs_path(p))
                .map(|m| m.is_file())
                .unwrap_or(false);
            if !is_file {
                return Err(CoreError::InvalidInput(format!(
                    "{what}: файл не найден: {}",
                    p.display()
                )));
            }
            Ok(Some(p.clone()))
        };
        let notify_complete_setting: Option<Option<PathBuf>> =
            match &patch.notify_sound_file_complete {
                Some(p) => Some(check_sound(p, "звук завершения")?),
                None => None,
            };
        let notify_error_setting: Option<Option<PathBuf>> = match &patch.notify_sound_file_error {
            Some(p) => Some(check_sound(p, "звук ошибки")?),
            None => None,
        };
        // Валидируем весь патч до изменений настроек и любых побочных эффектов
        // (сохранение ключей в диспетчер учётных данных, запись в Store),
        // иначе ошибка в одном поле оставляла бы применёнными другие.
        let checked_concurrency = match patch.concurrency {
            Some(c) if c == 0 || c > MAX_CONCURRENCY => {
                return Err(CoreError::InvalidInput(format!(
                    "concurrency должно быть от 1 до {MAX_CONCURRENCY}, получено {c}"
                )));
            }
            other => other,
        };
        let checked_max_active_tasks = match patch.max_active_tasks {
            Some(n) if n == 0 || n > yd_core::settings::MAX_ACTIVE_TASKS_LIMIT => {
                return Err(CoreError::InvalidInput(format!(
                    "max_active_tasks должно быть от 1 до {}, получено {n}",
                    yd_core::settings::MAX_ACTIVE_TASKS_LIMIT
                )));
            }
            other => other,
        };
        if let Some(v) = patch.speed_limit_kbps
            && v > 10_000_000
        {
            return Err(CoreError::InvalidInput(
                "лимит скорости должен быть не больше 10 000 Мбит/с".into(),
            ));
        }
        if let Some(d) = &patch.default_dest_dir
            && d.as_os_str().is_empty()
        {
            return Err(CoreError::InvalidInput(
                "пустая папка скачивания по умолчанию".into(),
            ));
        }
        let checked_mcp_paths: Option<Vec<std::path::PathBuf>> = match &patch.mcp_allowed_paths {
            Some(paths) => {
                let mut out: Vec<std::path::PathBuf> = Vec::new();
                for p in paths {
                    if p.as_os_str().to_string_lossy().trim().is_empty() {
                        return Err(CoreError::InvalidInput(
                            "пустая папка в списке разрешённых MCP".into(),
                        ));
                    }
                    if !p.is_absolute() {
                        return Err(CoreError::InvalidInput(format!(
                            "папка MCP должна быть абсолютной: {}",
                            p.display()
                        )));
                    }
                    if p.components()
                        .any(|c| matches!(c, std::path::Component::ParentDir))
                    {
                        return Err(CoreError::InvalidInput(format!(
                            "путь MCP не должен содержать «..»: {}",
                            p.display()
                        )));
                    }
                    let key = p.to_string_lossy().to_lowercase();
                    if !out
                        .iter()
                        .any(|q| q.to_string_lossy().to_lowercase() == key)
                    {
                        out.push(p.clone());
                    }
                }
                Some(out)
            }
            None => None,
        };
        let checked_google_key: Option<Option<String>> = match &patch.google_api_key {
            Some(v) => {
                let v = v.trim();
                if v.is_empty() {
                    Some(None)
                } else if v.chars().any(char::is_whitespace) {
                    return Err(CoreError::InvalidInput(
                        "API-ключ Google не должен содержать пробелы".into(),
                    ));
                } else {
                    Some(Some(v.to_string()))
                }
            }
            None => None,
        };
        let mut cur = self.settings.write().expect("settings lock");
        // API-ключ Google Диска: в системное хранилище учётных данных (при
        // ошибке настройки не меняем), в state.db не пишется.
        if let Some(next) = checked_google_key {
            if self.persist_token {
                let keyring_loc = if cfg!(target_os = "macos") {
                    "связке ключей macOS"
                } else {
                    "диспетчере учётных данных Windows"
                };
                match &next {
                    Some(key) => crate::account::save_google_api_key(key).map_err(|e| {
                        CoreError::InvalidInput(format!(
                            "не удалось сохранить API-ключ Google в {keyring_loc}: {e}"
                        ))
                    })?,
                    None => crate::account::delete_google_api_key(),
                }
            }
            self.engine.google().set_key(next);
        }
        // Client secret: сначала в диспетчер учётных данных Windows (при ошибке
        // настройки не меняем), в state.db он не пишется.
        if let Some(v) = &patch.oauth_client_secret {
            let v = v.trim();
            let next = if v.is_empty() {
                None
            } else {
                Some(v.to_string())
            };
            if self.persist_token {
                let keyring_loc = if cfg!(target_os = "macos") {
                    "связке ключей macOS"
                } else {
                    "диспетчере учётных данных Windows"
                };
                match &next {
                    Some(sec) => crate::account::save_secret(sec).map_err(|e| {
                        CoreError::InvalidInput(format!(
                            "не удалось сохранить Client secret в {keyring_loc}: {e}"
                        ))
                    })?,
                    None => crate::account::delete_secret(),
                }
            }
            cur.oauth_client_secret = next;
        }
        if let Some(c) = checked_concurrency {
            cur.concurrency = c;
        }
        if let Some(n) = checked_max_active_tasks {
            cur.max_active_tasks = n;
        }
        if let Some(v) = patch.verify_after_download {
            cur.verify_after_download = v;
        }
        if let Some(v) = patch.keep_part_on_cancel {
            cur.keep_part_on_cancel = v;
        }
        if let Some(v) = patch.preserve_root_folder {
            cur.preserve_root_folder = v;
        }
        if let Some(v) = patch.overwrite_uploads {
            cur.overwrite_uploads = v;
        }
        if let Some(v) = patch.show_drop_zone {
            cur.show_drop_zone = v;
        }
        if let Some(v) = patch.total_format {
            cur.total_format = v;
        }
        if let Some(v) = patch.files_format {
            cur.files_format = v;
        }
        if let Some(v) = patch.theme {
            cur.theme = v;
        }
        if let Some(v) = patch.log_open {
            cur.log_open = v;
        }
        if let Some(v) = &patch.oauth_client_id {
            let v = v.trim();
            cur.oauth_client_id = if v.is_empty() {
                None
            } else {
                Some(v.to_string())
            };
        }
        if let Some(v) = patch.check_updates_on_start {
            cur.check_updates_on_start = v;
        }
        if let Some(v) = patch.netcheck_external_geo {
            cur.netcheck_external_geo = v;
        }
        if let Some(v) = patch.mcp_enabled {
            cur.mcp_enabled = v;
        }
        if let Some(v) = patch.mcp_allow_write {
            cur.mcp_allow_write = v;
        }
        if let Some(v) = patch.mcp_allow_all_paths {
            cur.mcp_allow_all_paths = v;
        }
        if let Some(v) = patch.notify_sound {
            cur.notify_sound_complete = v;
            cur.notify_sound_error = v;
        }
        if let Some(v) = patch.notify_sound_complete {
            cur.notify_sound_complete = v;
        }
        if let Some(v) = patch.notify_sound_error {
            cur.notify_sound_error = v;
        }
        if let Some(v) = notify_complete_setting {
            cur.notify_sound_file_complete = v;
        }
        if let Some(v) = notify_error_setting {
            cur.notify_sound_file_error = v;
        }
        if let Some(v) = patch.show_ip {
            cur.show_ip = v;
        }
        if let Some(v) = patch.speed_limit_kbps {
            cur.speed_limit_kbps = v;
        }
        if let Some(v) = patch.ui_window_width {
            cur.ui_window_width = Some(v.clamp(640, 10000));
        }
        if let Some(v) = patch.ui_window_height {
            cur.ui_window_height = Some(v.clamp(480, 10000));
        }
        if let Some(v) = patch.ui_left_panel_width {
            cur.ui_left_panel_width = Some(v.clamp(240, 680));
        }
        if let Some(v) = patch.ui_log_height {
            cur.ui_log_height = Some(v.clamp(80, 600));
        }
        if let Some(v) = patch.privacy_mode {
            cur.privacy_mode = v;
        }
        if let Some(paths) = checked_mcp_paths {
            cur.mcp_allowed_paths = paths;
        }
        if let Some(d) = &patch.default_dest_dir {
            cur.default_dest_dir = Some(d.clone());
        }
        let json = serde_json::to_string(&*cur)?;
        self.store.set_setting(SETTINGS_KEY, &json)?;
        // Число одновременных загрузок меняется на лету (новые/возобновлённые задачи).
        self.engine.set_concurrency(cur.concurrency);
        self.engine.set_max_active_tasks(cur.max_active_tasks);
        self.engine.set_speed_limit_kbps(cur.speed_limit_kbps);
        let snapshot = cur.clone();
        drop(cur);
        tracing::info!("настройки обновлены");
        Ok(self.settings_view(snapshot))
    }

    // ---------- Задачи ----------

    /// Создать задачу загрузки по публичной ссылке и сразу её запустить.
    /// `dest_dir = None` → папка по умолчанию из настроек.
    pub async fn create_download(&self, req: CreateDownloadRequest) -> CoreResult<TaskId> {
        let s = self.settings();
        let dest = req.dest_dir.unwrap_or_else(|| s.default_download_dir());
        let concurrency = req.concurrency.unwrap_or(s.concurrency);
        if concurrency == 0 || concurrency > MAX_CONCURRENCY {
            return Err(CoreError::InvalidInput(format!(
                "concurrency должно быть от 1 до {MAX_CONCURRENCY}"
            )));
        }
        let options = TaskOptions {
            concurrency: Some(concurrency),
            verify: req.verify.unwrap_or(s.verify_after_download),
            keep_part_on_cancel: s.keep_part_on_cancel,
            preserve_root_folder: s.preserve_root_folder,
            overwrite_uploads: s.overwrite_uploads,
        };
        let id = self.engine.create_download_task(&req.url, dest, options)?;
        self.engine
            .handle(Command::StartDownload {
                task_id: id.clone(),
            })
            .await?;
        tracing::info!(task = %id, "создана задача скачивания");
        Ok(id)
    }

    /// Создать задачу выгрузки локальных файлов/папок на свой Диск и сразу
    /// её запустить. Нужен подключённый аккаунт (OAuth-токен).
    pub async fn create_upload(&self, req: CreateUploadRequest) -> CoreResult<TaskId> {
        if !self.api.has_token() {
            return Err(CoreError::InvalidInput(
                "аккаунт Яндекс.Диска не подключён: введите OAuth-токен в настройках".into(),
            ));
        }
        let s = self.settings();
        let concurrency = req.concurrency.unwrap_or(s.concurrency);
        if concurrency == 0 || concurrency > MAX_CONCURRENCY {
            return Err(CoreError::InvalidInput(format!(
                "concurrency должно быть от 1 до {MAX_CONCURRENCY}"
            )));
        }
        let options = TaskOptions {
            concurrency: Some(concurrency),
            verify: s.verify_after_download,
            keep_part_on_cancel: s.keep_part_on_cancel,
            preserve_root_folder: s.preserve_root_folder,
            overwrite_uploads: req.overwrite.unwrap_or(s.overwrite_uploads),
        };
        let id = self
            .engine
            .create_upload_task(req.paths, &req.dest_dir, options)?;
        self.engine
            .handle(Command::StartUpload {
                task_id: id.clone(),
            })
            .await?;
        tracing::info!(task = %id, "создана задача выгрузки");
        Ok(id)
    }

    fn ensure_exists(&self, id: &str) -> CoreResult<()> {
        if self.engine.snapshot_task(id)?.is_none() {
            return Err(CoreError::NotFound(format!("задача {id}")));
        }
        Ok(())
    }

    pub async fn pause(&self, id: &str) -> CoreResult<()> {
        self.ensure_exists(id)?;
        let r = self.engine.handle(Command::Pause(id.to_string())).await;
        if r.is_ok() {
            tracing::info!(task = %id, "пауза");
        }
        r
    }

    pub async fn resume(&self, id: &str) -> CoreResult<()> {
        self.ensure_exists(id)?;
        let r = self.engine.handle(Command::Resume(id.to_string())).await;
        if r.is_ok() {
            tracing::info!(task = %id, "продолжение");
        }
        r
    }

    pub async fn cancel(&self, id: &str) -> CoreResult<()> {
        self.ensure_exists(id)?;
        let r = self.engine.handle(Command::Cancel(id.to_string())).await;
        if r.is_ok() {
            tracing::info!(task = %id, "отмена");
        }
        r
    }

    pub async fn verify(&self, id: &str) -> CoreResult<()> {
        self.ensure_exists(id)?;
        let r = self
            .engine
            .handle(Command::VerifyOnly(id.to_string()))
            .await;
        if r.is_ok() {
            tracing::info!(task = %id, "проверка хэшей");
        }
        r
    }

    /// Перепроверить публичную ссылку задачи на новые файлы и докачать их
    /// (уже скачанные файлы не трогаются).
    pub async fn rescan_download(&self, id: &str) -> CoreResult<RescanResponse> {
        self.ensure_exists(id)?;
        let out = self.engine.rescan_download(id).await?;
        tracing::info!(
            task = %id,
            added = out.added_files,
            "проверка новых файлов задачи"
        );
        Ok(RescanResponse {
            added_files: out.added_files,
            total_files: out.total_files,
        })
    }

    /// Включить/выключить автопроверку новых файлов у задачи скачивания по
    /// публичной ссылке; интервал в минутах (1..=1440).
    pub fn set_auto_rescan(
        &self,
        id: &str,
        enabled: bool,
        interval_minutes: Option<u32>,
    ) -> CoreResult<Task> {
        self.ensure_exists(id)?;
        let task = self.engine.set_auto_rescan(id, enabled, interval_minutes)?;
        tracing::info!(
            task = %id,
            enabled,
            interval = task.auto_rescan_interval_minutes,
            "автопроверка новых файлов"
        );
        Ok(task)
    }

    /// Тик фонового планировщика автопроверки.
    pub fn auto_rescan_tick(self: &Arc<Self>) -> CoreResult<Vec<String>> {
        self.engine
            .auto_rescan_tick(yd_engine::engine::now_unix_secs())
    }

    /// Отметить файлы задачи скачивания как «не скачивать» (Skipped) или
    /// вернуть их в очередь (Pending).
    pub fn set_files_skipped(&self, id: &str, indices: &[u32], skipped: bool) -> CoreResult<()> {
        self.ensure_exists(id)?;
        self.engine.set_files_skipped(id, indices, skipped)
    }

    pub async fn remove(&self, id: &str) -> CoreResult<()> {
        self.ensure_exists(id)?;
        let r = self.engine.handle(Command::Remove(id.to_string())).await;
        let _ = self.store.delete_public_links(id);
        if r.is_ok() {
            tracing::info!(task = %id, "задача удалена");
        }
        r
    }

    /// Удалить задачу вместе со скачанными файлами (только скачивание).
    pub async fn remove_with_files(&self, id: &str) -> CoreResult<u64> {
        self.ensure_exists(id)?;
        let n = self.engine.remove_with_files(id).await?;
        let _ = self.store.delete_public_links(id);
        tracing::info!(task = %id, files = n, "задача удалена вместе с файлами");
        Ok(n)
    }

    /// Список задач (свежие снимки из движка поверх сохранённых в Store).
    pub fn list_tasks(&self) -> CoreResult<Vec<Task>> {
        let mut tasks = self.store.list_tasks()?;
        for t in tasks.iter_mut() {
            if let Some(live) = self.engine.snapshot_task(&t.id)? {
                *t = live;
            }
        }
        Ok(tasks)
    }

    /// Очередь активных задач: лимит, активные и ожидающие id.
    pub fn queue_status(&self) -> QueueStatus {
        let s = self.engine.queue_snapshot();
        QueueStatus {
            limit: s.limit,
            active: s.active,
            waiting: s.waiting,
        }
    }

    /// Перенести ожидающую задачу в начало очереди.
    pub fn promote_task(&self, id: &str) -> CoreResult<()> {
        self.ensure_exists(id)?;
        let waiting = self.engine.queue_snapshot().waiting;
        if !waiting.iter().any(|w| w == id) {
            return Err(CoreError::InvalidInput("задача не в очереди".into()));
        }
        let _ = self.engine.queue_promote(id)?;
        tracing::info!(task = %id, "задача поднята в начало очереди");
        Ok(())
    }

    /// Запустить ожидающую задачу немедленно (при необходимости приостановив
    /// активную — `preempt_task_id` или последнюю получившую слот).
    pub fn start_now_task(
        &self,
        id: &str,
        preempt_task_id: Option<&str>,
    ) -> CoreResult<StartNowResponse> {
        self.ensure_exists(id)?;
        let preempted = self.engine.start_now(id, preempt_task_id)?;
        tracing::info!(
            task = %id,
            preempted = ?preempted,
            "задача запущена сейчас"
        );
        Ok(StartNowResponse {
            preempted_task_id: preempted,
        })
    }

    /// Поставить на паузу все активные и ожидающие задачи.
    pub fn pause_all_tasks(&self) -> CoreResult<QueueActionResponse> {
        let affected = self.engine.pause_all()?;
        tracing::info!(affected, "пауза всех задач");
        Ok(QueueActionResponse { affected })
    }

    /// Продолжить все задачи на паузе.
    pub async fn resume_all_tasks(&self) -> CoreResult<QueueActionResponse> {
        let affected = self.engine.resume_all().await?;
        tracing::info!(affected, "продолжены все задачи");
        Ok(QueueActionResponse { affected })
    }

    /// Переименовать задачу (пустое имя — вернуть название по умолчанию).
    pub fn rename_task(&self, id: &str, title: Option<String>) -> CoreResult<TaskDetail> {
        self.engine.rename_task(id, title)?;
        self.task_detail(id, false)
    }

    /// Деталь задачи: весь список файлов (совместимость; для больших задач
    /// лучше `task_detail_page`).
    pub fn task_detail(&self, id: &str, only_failed: bool) -> CoreResult<TaskDetail> {
        self.task_detail_page(id, only_failed, 0, 0)
    }

    /// Деталь задачи с окном файлов: `limit == 0` — без ограничения (весь
    /// список), иначе отдаётся окно `offset..offset+limit`; `total` — сколько
    /// всего файлов подходит под фильтр. Для 100-тысячных задач читается и
    /// разбирается только окно (Store::files_page).
    pub fn task_detail_page(
        &self,
        id: &str,
        only_failed: bool,
        offset: u32,
        limit: u32,
    ) -> CoreResult<TaskDetail> {
        let task = self
            .engine
            .snapshot_task(id)?
            .ok_or_else(|| CoreError::NotFound(format!("задача {id}")))?;
        let (files, total) = if only_failed {
            // Проблемных файлов обычно мало; фильтруем полный список.
            let all = self.engine.snapshot_files(id)?;
            let failed: Vec<yd_core::FileEntry> = all
                .into_iter()
                .filter(|f| matches!(f.status, FileStatus::Failed | FileStatus::Skipped))
                .collect();
            let total = failed.len() as u32;
            let page = failed.into_iter().skip(offset as usize);
            let files = if limit == 0 {
                page.collect()
            } else {
                page.take(limit as usize).collect()
            };
            (files, total)
        } else if limit == 0 && offset == 0 {
            let files = self.engine.snapshot_files(id)?;
            let total = files.len() as u32;
            (files, total)
        } else {
            self.engine.files_page(id, offset, limit)?
        };
        Ok(TaskDetail {
            task,
            files,
            total,
            offset,
            limit,
        })
    }

    /// Вернуть к скачиванию все пропущенные файлы задачи («Все»).
    pub fn unskip_all_files(&self, id: &str) -> CoreResult<()> {
        self.engine.unskip_all_files(id)
    }

    /// Разовый пересчёт счётчиков пропущенных файлов у старых задач
    /// (сохранённых до появления `skipped_files`/`skipped_bytes`).
    pub fn repair_skipped_counters(&self, id: &str) -> CoreResult<bool> {
        self.engine.repair_skipped_counters(id)
    }

    pub fn status(&self) -> CoreResult<StatusResponse> {
        let tasks = self.list_tasks()?;
        Ok(StatusResponse {
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            api_version: API_VERSION,
            pid: std::process::id(),
            concurrency: self.settings().concurrency,
            active_tasks: tasks.iter().filter(|t| t.status.is_active()).count(),
        })
    }

    // ---------- Аккаунт Яндекс.Диска (OAuth) ----------

    /// Есть ли сейчас токен (в памяти/диспетчере учётных данных).
    pub fn token_present(&self) -> bool {
        self.api.has_token()
    }

    fn no_token_error() -> ApiError {
        ApiError::Api {
            status: 401,
            code: "NoToken".into(),
            message: "аккаунт Яндекс.Диска не подключён: введите OAuth-токен".into(),
            retry_after: None,
        }
    }

    /// Информация об аккаунте (нужен токен). Нет токена → ошибка с кодом 401/NoToken.
    /// При 401/403 от Яндекса и наличии refresh-токена пробует обновить токен
    /// и повторить запрос один раз.
    pub async fn account_info(&self) -> Result<DiskInfo, ApiError> {
        if !self.api.has_token() {
            return Err(Self::no_token_error());
        }
        match self.api.disk_info().await {
            Ok(info) => Ok(info),
            Err(e) if matches!(e.status(), Some(401) | Some(403)) => {
                let has_refresh = self
                    .token_meta
                    .read()
                    .unwrap_or_else(|x| x.into_inner())
                    .refresh_token
                    .is_some();
                if has_refresh && self.refresh_access_token().await.is_ok() {
                    self.api.disk_info().await
                } else {
                    Err(e)
                }
            }
            Err(e) => Err(e),
        }
    }

    /// Запомнить, каким способом подключён аккаунт (`code` / `token`).
    fn set_auth_method(&self, method: Option<&str>) {
        let mut w = self.settings.write().expect("settings lock");
        let v = method.map(|s| s.to_string());
        if w.account_auth_method == v {
            return;
        }
        w.account_auth_method = v;
        if let Ok(json) = serde_json::to_string(&*w) {
            let _ = self.store.set_setting(SETTINGS_KEY, &json);
        }
    }

    /// Определить способ подключения для аккаунта, который подключили до
    /// появления `account_auth_method`: вход по коду оставляет в диспетчере
    /// учётных данных метаданные с refresh-токеном, ручной токен — нет.
    /// Заполняет и сохраняет настройку один раз; возвращает найденный способ.
    fn backfill_auth_method(&self) -> Option<&'static str> {
        if !self.api.has_token() {
            return None;
        }
        let has_refresh = self
            .token_meta
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .refresh_token
            .is_some();
        let mut w = self.settings.write().expect("settings lock");
        if w.account_auth_method
            .as_deref()
            .is_some_and(|m| !m.trim().is_empty())
        {
            return None;
        }
        let method = if has_refresh { "code" } else { "token" };
        w.account_auth_method = Some(method.to_string());
        if let Ok(json) = serde_json::to_string(&*w) {
            let _ = self.store.set_setting(SETTINGS_KEY, &json);
        }
        Some(method)
    }

    /// Подключить аккаунт по OAuth-токену: проверить запросом `GET /v1/disk`
    /// и сохранить в диспетчер учётных данных. Неверный токен отклоняется.
    pub async fn set_token(&self, token: &str) -> Result<DiskInfo, ApiError> {
        self.set_token_with_method(token, "token").await
    }

    /// То же, что `set_token`, но с записью способа подключения (`token` / `code`).
    pub async fn set_token_with_method(
        &self,
        token: &str,
        method: &str,
    ) -> Result<DiskInfo, ApiError> {
        self.set_token_inner(token, method, None, None).await
    }

    /// Подключить аккаунт токеном из OAuth (device flow): вместе с access-токеном
    /// сохраняются refresh-токен и срок жизни для автоматического продления.
    async fn set_token_oauth(
        &self,
        tok: &yd_api::OAuthToken,
        method: &str,
    ) -> Result<DiskInfo, ApiError> {
        self.set_token_inner(
            &tok.access_token,
            method,
            tok.refresh_token.clone(),
            tok.expires_in,
        )
        .await
    }

    async fn set_token_inner(
        &self,
        token: &str,
        method: &str,
        refresh_token: Option<String>,
        expires_in: Option<u64>,
    ) -> Result<DiskInfo, ApiError> {
        let token = token.trim().trim_start_matches("OAuth ").trim().to_string();
        if token.is_empty() {
            return Err(ApiError::Api {
                status: 400,
                code: "EmptyToken".into(),
                message: "пустой токен".into(),
                retry_after: None,
            });
        }
        let prev = self.api.token();
        let prev_meta = self
            .token_meta
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        self.api.set_token(Some(token.clone()));
        match self.api.disk_info().await {
            Ok(info) => {
                if self.persist_token
                    && let Err(e) = crate::account::save_token(&token)
                {
                    // Не сохранили — не делаем вид, что аккаунт подключён:
                    // после перезапуска токена бы не было.
                    self.api.set_token(prev);
                    return Err(ApiError::Api {
                        status: 500,
                        code: "TokenSaveFailed".into(),
                        message: format!(
                            "не удалось сохранить токен в диспетчере учётных данных Windows: {e}"
                        ),
                        retry_after: None,
                    });
                }
                let now = now_unix();
                let new_meta = match refresh_token.filter(|s| !s.trim().is_empty()) {
                    Some(rt) => TokenMeta {
                        refresh_token: Some(rt),
                        expires_at: expires_in.map(|s| now.saturating_add(s)),
                        refreshed_at: Some(now),
                    },
                    None => TokenMeta::default(),
                };
                if self.persist_token {
                    if new_meta.refresh_token.is_some() {
                        if let Err(e) = crate::account::save_token_meta(&new_meta) {
                            tracing::warn!(
                                "не удалось сохранить метаданные OAuth-токена в диспетчер учётных данных: {e}"
                            );
                        }
                    } else {
                        crate::account::delete_token_meta();
                    }
                }
                *self.token_meta.write().unwrap_or_else(|e| e.into_inner()) = new_meta;
                self.set_auth_method(Some(method));
                tracing::info!(method = %method, "аккаунт подключён");
                Ok(info)
            }
            Err(e) => {
                self.api.set_token(prev);
                *self.token_meta.write().unwrap_or_else(|e| e.into_inner()) = prev_meta;
                if matches!(e.status(), Some(400 | 401 | 403)) {
                    Err(ApiError::Api {
                        status: 400,
                        code: "BadToken".into(),
                        message: format!("Яндекс не принял токен: {e}"),
                        retry_after: None,
                    })
                } else {
                    // Сеть/таймаут/429/5xx — это не «неверный токен»: отдаём
                    // исходную ошибку, чтобы пользователь видел реальную причину.
                    Err(e)
                }
            }
        }
    }

    /// Отключить аккаунт: убрать токен из памяти и из диспетчера учётных данных.
    pub fn logout(&self) {
        self.set_auth_method(None);
        self.api.set_token(None);
        *self.token_meta.write().unwrap_or_else(|e| e.into_inner()) = TokenMeta::default();
        if self.persist_token {
            crate::account::delete_token();
            crate::account::delete_token_meta();
        }
        tracing::info!("аккаунт отключён");
    }

    /// Обновить access-токен по refresh-токену (с сохранением в хранилище).
    async fn refresh_access_token(&self) -> Result<(), String> {
        let _guard = self.refresh_lock.lock().await;
        let meta = self
            .token_meta
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let rt = meta
            .refresh_token
            .clone()
            .ok_or_else(|| "нет refresh-токена".to_string())?;
        let app = self.oauth_app().map_err(|e| e.to_string())?;
        let oc = yd_api::OAuthClient::new(self.api.http_client().clone());
        let tok = oc.refresh_token(&app, &rt).await?;
        let now = now_unix();
        let new_meta = TokenMeta {
            refresh_token: tok
                .refresh_token
                .clone()
                .filter(|s| !s.trim().is_empty())
                .or(Some(rt)),
            expires_at: tok.expires_in.map(|s| now.saturating_add(s)),
            refreshed_at: Some(now),
        };
        if self.persist_token {
            crate::account::save_token(&tok.access_token)
                .map_err(|e| format!("сохранение обновлённого токена: {e}"))?;
            if let Err(e) = crate::account::save_token_meta(&new_meta) {
                tracing::warn!("не удалось сохранить метаданные обновлённого токена: {e}");
            }
        }
        self.api.set_token(Some(tok.access_token.clone()));
        *self.token_meta.write().unwrap_or_else(|e| e.into_inner()) = new_meta;
        tracing::info!("OAuth-токен обновлён по refresh-токену");
        Ok(())
    }

    /// Проверить срок жизни токена и при необходимости обновить его. Возвращает
    /// `true`, если токен был обновлён.
    async fn refresh_token_if_needed(&self) -> bool {
        let meta = self
            .token_meta
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if meta.refresh_token.is_none() || !token_needs_refresh(&meta, now_unix()) {
            return false;
        }
        match self.refresh_access_token().await {
            Ok(()) => true,
            Err(e) => {
                tracing::warn!("не удалось обновить OAuth-токен: {e}");
                false
            }
        }
    }

    // ---------- Вход по коду (device flow) ----------

    fn oauth_app(&self) -> CoreResult<yd_api::OAuthApp> {
        let s = self.settings();
        let cid = s
            .oauth_client_id
            .clone()
            .unwrap_or_default()
            .trim()
            .to_string();
        if cid.is_empty() {
            return Err(CoreError::InvalidInput(
                "не задан ClientID приложения Яндекс OAuth: укажите oauth_client_id в настройках"
                    .into(),
            ));
        }
        Ok(yd_api::OAuthApp {
            client_id: cid,
            client_secret: s
                .oauth_client_secret
                .clone()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty()),
        })
    }

    /// Текущее состояние входа по коду.
    pub fn device_state(&self) -> DeviceState {
        self.device
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Начать вход по коду: запросить у Яндекса `user_code`, показать его
    /// пользователю и в фоне опрашивать токен (`device_flow`).
    pub async fn device_start(self: &Arc<Self>) -> CoreResult<DeviceState> {
        let app = self.oauth_app()?;
        let oc = yd_api::OAuthClient::new(self.api.http_client().clone());
        // Один раз генерируем device_id и сохраняем в настройках.
        let device_id = {
            let cur = self.settings();
            match cur.oauth_device_id.clone().filter(|v| v.len() >= 6) {
                Some(id) => id,
                None => {
                    let id = uuid::Uuid::new_v4().to_string();
                    let mut w = self.settings.write().expect("settings lock");
                    w.oauth_device_id = Some(id.clone());
                    let json = serde_json::to_string(&*w)?;
                    self.store.set_setting(SETTINGS_KEY, &json)?;
                    id
                }
            }
        };
        let dc = oc
            .request_device_code(&app, Some(&device_id), Some("Diskorust"))
            .await
            .map_err(CoreError::Api)?;
        let state = DeviceState {
            state: "pending".to_string(),
            user_code: Some(dc.user_code.clone()),
            verification_url: Some(dc.verify_url()),
            message: Some(
                "Введите код на странице Яндекса и нажмите «Разрешить» — аккаунт подключится сам."
                    .to_string(),
            ),
        };
        *self.device.write().unwrap_or_else(|e| e.into_inner()) = state.clone();

        let svc = self.clone();
        let device_code = dc.device_code.clone();
        let mut interval = dc.interval.max(1);
        let expires = dc.expires_in.unwrap_or(300).max(30);
        tokio::spawn(async move {
            let started = std::time::Instant::now();
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(interval)).await;
                if started.elapsed().as_secs() >= expires {
                    *svc.device.write().unwrap_or_else(|e| e.into_inner()) = DeviceState {
                        state: "error".to_string(),
                        message: Some("Код устарел — нажмите «Подключить аккаунт» ещё раз.".into()),
                        ..Default::default()
                    };
                    return;
                }
                let Some(app) = svc.oauth_app().ok() else {
                    return;
                };
                let oc = yd_api::OAuthClient::new(svc.api.http_client().clone());
                match oc.poll_token(&app, &device_code).await {
                    Ok(yd_api::TokenPoll::Pending) => continue,
                    Ok(yd_api::TokenPoll::SlowDown) => {
                        // RFC 8628: увеличиваем интервал на 5 с и далее опрашиваем реже.
                        interval = interval.saturating_add(5).min(120);
                        continue;
                    }
                    Ok(yd_api::TokenPoll::Token(tok)) => {
                        let res = svc.set_token_oauth(&tok, "code").await;
                        *svc.device.write().unwrap_or_else(|e| e.into_inner()) = match res {
                            Ok(info) => DeviceState {
                                state: "done".to_string(),
                                message: Some(format!(
                                    "Аккаунт подключён: {}",
                                    info.user
                                        .as_ref()
                                        .and_then(|u| u
                                            .login
                                            .clone()
                                            .or_else(|| u.display_name.clone()))
                                        .unwrap_or_else(|| "аккаунт".into())
                                )),
                                ..Default::default()
                            },
                            Err(e) => DeviceState {
                                state: "error".to_string(),
                                message: Some(format!(
                                    "токен получен, но подключить аккаунт не удалось: {e}"
                                )),
                                ..Default::default()
                            },
                        };
                        return;
                    }
                    Err(e) => {
                        *svc.device.write().unwrap_or_else(|e| e.into_inner()) = DeviceState {
                            state: "error".to_string(),
                            message: Some(e),
                            ..Default::default()
                        };
                        return;
                    }
                }
            }
        });
        Ok(state)
    }

    /// Список папки на своём Диске.
    pub async fn list_remote(
        &self,
        path: &str,
        limit: u32,
        offset: u32,
    ) -> Result<PublicMeta, ApiError> {
        if !self.api.has_token() {
            return Err(Self::no_token_error());
        }
        self.api
            .list_folder(path, limit.clamp(1, 1000), offset)
            .await
    }

    /// Создать папку на своём Диске (существующая — не ошибка).
    pub async fn create_remote_folder(&self, path: &str) -> CoreResult<()> {
        if !self.api.has_token() {
            return Err(CoreError::InvalidInput(
                "аккаунт Яндекс.Диска не подключён: введите OAuth-токен в настройках".into(),
            ));
        }
        let path = path.trim();
        if path.is_empty() || path == "/" {
            return Err(CoreError::InvalidInput("не указан путь папки".into()));
        }
        self.api
            .create_folder(path)
            .await
            .map_err(Self::api_core_err)
    }

    // ---------- Публичные ссылки (publish / unpublish) ----------

    fn api_core_err(e: yd_api::ApiError) -> CoreError {
        CoreError::Api(e.to_string())
    }

    /// Опубликовать один путь на своём Диске и вернуть публичную ссылку.
    pub async fn publish_path(&self, path: &str) -> CoreResult<PublicLink> {
        if !self.api.has_token() {
            return Err(CoreError::InvalidInput(
                "аккаунт Яндекс.Диска не подключён: введите OAuth-токен в настройках".into(),
            ));
        }
        self.api.publish(path).await.map_err(Self::api_core_err)?;
        let (url, key) = self
            .api
            .resource_public(path)
            .await
            .map_err(Self::api_core_err)?;
        let url = url.ok_or_else(|| {
            CoreError::Api(format!("Яндекс не вернул публичную ссылку для {path}"))
        })?;
        Ok(PublicLink {
            path: path.to_string(),
            url,
            public_key: key,
        })
    }

    /// Закрыть публичный доступ к пути на своём Диске.
    pub async fn unpublish_path(&self, path: &str) -> CoreResult<()> {
        if !self.api.has_token() {
            return Err(CoreError::InvalidInput(
                "аккаунт Яндекс.Диска не подключён: введите OAuth-токен в настройках".into(),
            ));
        }
        self.api.unpublish(path).await.map_err(Self::api_core_err)
    }

    /// Корневые пути на Диске, соответствующие выгруженным путям задачи.
    fn upload_task_paths(&self, id: &str) -> CoreResult<Vec<String>> {
        let task = self
            .engine
            .snapshot_task(id)?
            .ok_or_else(|| CoreError::NotFound(format!("задача {id}")))?;
        if task.kind != yd_core::TaskKind::Upload {
            return Err(CoreError::InvalidInput(
                "публичная ссылка доступна только для задачи выгрузки".into(),
            ));
        }
        match &task.source {
            yd_core::TaskSource::LocalPaths { paths, dest_dir } => {
                let mut out = Vec::new();
                for p in paths {
                    let name = p
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .ok_or_else(|| {
                            CoreError::InvalidInput(format!("у пути нет имени: {}", p.display()))
                        })?;
                    out.push(yd_engine::upload::join_remote(dest_dir, &name));
                }
                Ok(out)
            }
            _ => Err(CoreError::InvalidInput(
                "задача не является выгрузкой на Диск".into(),
            )),
        }
    }

    /// Опубликовать выгруженное содержимое задачи выгрузки (все её корневые пути).
    pub async fn publish_task(&self, id: &str) -> CoreResult<PublishResponse> {
        let paths = self.upload_task_paths(id)?;
        let mut links = Vec::with_capacity(paths.len());
        for p in paths {
            links.push(self.publish_path(&p).await?);
        }
        // Запоминаем ссылки, чтобы они были видны после перезапуска.
        if let Ok(json) = serde_json::to_string(&links) {
            let _ = self.store.set_public_links(id, &json);
        }
        tracing::info!(task = %id, links = links.len(), "публикация включена");
        Ok(PublishResponse { links })
    }

    /// Закрыть публичный доступ для всех корневых путей задачи выгрузки.
    pub async fn unpublish_task(&self, id: &str) -> CoreResult<()> {
        let paths = self.upload_task_paths(id)?;
        for p in paths {
            self.unpublish_path(&p).await?;
        }
        let _ = self.store.delete_public_links(id);
        tracing::info!(task = %id, "публикация отключена");
        Ok(())
    }

    /// Сохранённые публичные ссылки задачи (переживают перезапуск).
    pub fn stored_public_links(&self, id: &str) -> CoreResult<Vec<PublicLink>> {
        match self.store.get_public_links(id)? {
            Some(json) => Ok(serde_json::from_str(&json)?),
            None => Ok(Vec::new()),
        }
    }

    /// Все сохранённые публичные ссылки: task_id → ссылки.
    pub fn stored_public_links_all(&self) -> CoreResult<Vec<(String, Vec<PublicLink>)>> {
        let mut out = Vec::new();
        for (id, json) in self.store.list_public_links()? {
            if let Ok(links) = serde_json::from_str::<Vec<PublicLink>>(&json)
                && !links.is_empty()
            {
                out.push((id, links));
            }
        }
        Ok(out)
    }

    // ---------- Подключение ----------

    /// Из какой страны/через какой IP приложение ходит в интернет. Гео
    /// (страна/город/провайдер) запрашивается у стороннего ipwho.is только
    /// при `netcheck_external_geo`; иначе — только IP с эндпоинта Яндекса.
    pub async fn connection_info(&self) -> Result<ConnectionInfo, yd_api::ApiError> {
        let allow_geo = self
            .settings
            .read()
            .expect("settings lock")
            .netcheck_external_geo;
        self.engine
            .api()
            .connection_info_with_external_geo(allow_geo)
            .await
    }

    // ---------- Обновления ----------

    /// Подменить базовый адрес GitHub API (для тестов на wiremock).
    pub fn set_update_base(&self, base: Option<String>) {
        *self.update_base.write().unwrap_or_else(|e| e.into_inner()) = base;
    }

    /// Проверить наличие новой версии на GitHub Releases и запомнить время
    /// проверки (чтобы автопроверка при запуске была не чаще раза в сутки).
    pub async fn check_updates(&self) -> CoreResult<UpdateStatus> {
        let base = {
            let g = self.update_base.read().unwrap_or_else(|e| e.into_inner());
            g.clone()
        };
        let http = self.api.http_client().clone();
        let client = match base {
            Some(b) => yd_api::UpdateClient::with_base(http, b),
            None => yd_api::UpdateClient::new(http),
        };
        let rel = client.latest(yd_api::GITHUB_REPO).await.map_err(|e| {
            let msg = match e.status() {
                Some(404) => "на GitHub ещё нет опубликованных релизов".to_string(),
                Some(403) | Some(429) => {
                    "GitHub временно ограничил число запросов — попробуйте позже".to_string()
                }
                _ => e.to_string(),
            };
            CoreError::GitHub(msg)
        })?;
        let current = env!("CARGO_PKG_VERSION").to_string();
        let has_update = yd_api::is_newer(&rel.version, &current);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        {
            let mut w = self.settings.write().expect("settings lock");
            w.last_update_check = Some(now);
            let json = serde_json::to_string(&*w)?;
            self.store.set_setting(SETTINGS_KEY, &json)?;
        }
        Ok(UpdateStatus {
            current,
            latest: rel.version,
            has_update,
            url: rel.url,
            notes: rel.notes,
            published_at: rel.published_at,
            checked_at: now,
            assets: rel.assets,
        })
    }

    // ---------- Контрольный сервер ----------

    /// Поднять loopback HTTP-API и записать `control.json`.
    pub async fn start_control(self: &Arc<Self>) -> CoreResult<ControlServer> {
        {
            // Планировщик автопроверки новых файлов: раз в 5 секунд проверяет,
            // у каких задач наступило время обхода, и запускает его в фоне.
            let svc = self.clone();
            tokio::spawn(async move {
                loop {
                    if let Err(e) = svc.auto_rescan_tick() {
                        tracing::warn!(error = %e, "планировщик автопроверки: ошибка");
                    }
                    tokio::time::sleep(AUTO_RESCAN_SCHEDULER_TICK).await;
                }
            });
        }
        if self.persist_token {
            let svc = self.clone();
            tokio::spawn(async move {
                loop {
                    let _ = svc.refresh_token_if_needed().await;
                    tokio::time::sleep(TOKEN_REFRESH_CHECK_INTERVAL).await;
                }
            });
        }
        crate::server::start(self.clone()).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn startup_leaves_data_files_inherited_from_folder() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        std::fs::create_dir_all(&data).unwrap();
        let before = crate::file_acl::dacl_sddl(&data).expect("DACL папки данных до запуска");
        let _svc = AppService::with_options(AppPaths::with_data_dir(&data), None, false).unwrap();
        let after = crate::file_acl::dacl_sddl(&data).expect("DACL папки данных после запуска");
        assert_eq!(
            crate::file_acl::dacl_aces(&before),
            crate::file_acl::dacl_aces(&after),
            "запуск не должен менять DACL общей папки данных (портативный режим)"
        );
        let probe_dir = data.join("probe_dir");
        std::fs::create_dir_all(&probe_dir).unwrap();
        assert_eq!(
            crate::file_acl::dacl_aces(&crate::file_acl::dacl_sddl(&data.join("logs")).unwrap()),
            crate::file_acl::dacl_aces(&crate::file_acl::dacl_sddl(&probe_dir).unwrap()),
            "logs должен наследовать права папки данных, а не owner-only DACL"
        );
        let probe_file = data.join("probe.txt");
        std::fs::write(&probe_file, b"x").unwrap();
        assert_eq!(
            crate::file_acl::dacl_aces(
                &crate::file_acl::dacl_sddl(&data.join("state.db")).unwrap()
            ),
            crate::file_acl::dacl_aces(&crate::file_acl::dacl_sddl(&probe_file).unwrap()),
            "state.db должен наследовать права папки данных (доступен после переустановки Windows)"
        );
    }

    #[cfg(windows)]
    #[test]
    fn old_private_state_db_acl_is_restored_to_inherited() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        std::fs::create_dir_all(&data).unwrap();
        {
            let _svc =
                AppService::with_options(AppPaths::with_data_dir(&data), None, false).unwrap();
        }
        let db = data.join("state.db");
        let probe = data.join("probe.txt");
        std::fs::write(&probe, b"x").unwrap();
        let expected = crate::file_acl::dacl_sddl(&probe).unwrap();
        crate::file_acl::apply_private_dacl_for_test(&db);
        assert_ne!(crate::file_acl::dacl_sddl(&db).unwrap(), expected);
        let _svc = AppService::with_options(AppPaths::with_data_dir(&data), None, false).unwrap();
        assert_eq!(
            crate::file_acl::dacl_aces(&crate::file_acl::dacl_sddl(&db).unwrap()),
            crate::file_acl::dacl_aces(&expected),
            "старая owner-only DACL state.db должна вернуться к наследованию"
        );
    }

    fn test_service(paths: AppPaths) -> yd_core::CoreResult<Arc<AppService>> {
        AppService::with_options(paths, None, false)
    }

    #[test]
    fn settings_persist_and_default_dir_applies() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::with_data_dir(dir.path().join("data"));
        let svc = test_service(paths.clone()).unwrap();
        assert_eq!(
            svc.settings().concurrency,
            yd_core::settings::DEFAULT_CONCURRENCY
        );
        assert_eq!(
            svc.settings().max_active_tasks,
            yd_core::settings::DEFAULT_MAX_ACTIVE_TASKS
        );
        assert_eq!(svc.engine().max_active_tasks(), 2);

        let custom = dir.path().join("Мои загрузки");
        let resp = svc
            .update_settings(&SettingsPatch {
                concurrency: Some(4),
                max_active_tasks: Some(3),
                default_dest_dir: Some(custom.clone()),
                overwrite_uploads: Some(true),
                theme: Some(yd_core::ThemePreference::Dark),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(resp.settings.concurrency, 4);
        assert_eq!(resp.settings.max_active_tasks, 3);
        assert_eq!(resp.default_dest_dir, custom);
        assert!(resp.settings.overwrite_uploads);
        assert!(resp.settings.show_drop_zone);
        assert_eq!(resp.settings.theme, yd_core::ThemePreference::Dark);
        assert_eq!(svc.engine().concurrency(), 4);
        assert_eq!(svc.engine().max_active_tasks(), 3);

        let resp = svc
            .update_settings(&SettingsPatch {
                show_drop_zone: Some(false),
                ..Default::default()
            })
            .unwrap();
        assert!(!resp.settings.show_drop_zone);

        drop(svc);
        let svc2 = test_service(paths).unwrap();
        assert_eq!(svc2.settings().concurrency, 4);
        assert_eq!(svc2.settings().max_active_tasks, 3);
        assert_eq!(svc2.engine().max_active_tasks(), 3);
        assert!(svc2.settings().overwrite_uploads);
        assert!(!svc2.settings().show_drop_zone);
        assert_eq!(svc2.settings().theme, yd_core::ThemePreference::Dark);
        assert_eq!(svc2.settings().default_download_dir(), custom);
        assert_eq!(svc2.settings_response().default_dest_dir, custom);

        let err = svc2
            .update_settings(&SettingsPatch {
                concurrency: Some(0),
                ..Default::default()
            })
            .unwrap_err();
        assert!(matches!(err, CoreError::InvalidInput(_)));
        for bad in [0, 9] {
            let err = svc2
                .update_settings(&SettingsPatch {
                    max_active_tasks: Some(bad),
                    ..Default::default()
                })
                .unwrap_err();
            assert!(matches!(err, CoreError::InvalidInput(_)));
        }
    }

    #[test]
    fn mint_theme_persists() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::with_data_dir(dir.path().join("data"));
        let svc = test_service(paths.clone()).unwrap();
        let resp = svc
            .update_settings(&SettingsPatch {
                theme: Some(yd_core::ThemePreference::Mint),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(resp.settings.theme, yd_core::ThemePreference::Mint);
        drop(svc);
        let svc2 = test_service(paths).unwrap();
        assert_eq!(svc2.settings().theme, yd_core::ThemePreference::Mint);
        assert_eq!(svc2.settings().theme.label(), "светлая мята");
    }

    #[test]
    fn speed_limit_persists_and_validates() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::with_data_dir(dir.path().join("data"));
        let svc = test_service(paths.clone()).unwrap();
        assert_eq!(svc.settings().speed_limit_kbps, 0);
        let resp = svc
            .update_settings(&SettingsPatch {
                speed_limit_kbps: Some(5500),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(resp.settings.speed_limit_kbps, 5500);
        drop(svc);
        let svc2 = test_service(paths).unwrap();
        assert_eq!(svc2.settings().speed_limit_kbps, 5500);
        let err = svc2
            .update_settings(&SettingsPatch {
                speed_limit_kbps: Some(20_000_000),
                ..Default::default()
            })
            .unwrap_err();
        assert!(matches!(err, CoreError::InvalidInput(_)));
    }

    #[test]
    fn privacy_mode_persists() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::with_data_dir(dir.path().join("data"));
        let svc = test_service(paths.clone()).unwrap();
        assert!(!svc.settings().privacy_mode);
        let resp = svc
            .update_settings(&SettingsPatch {
                privacy_mode: Some(true),
                ..Default::default()
            })
            .unwrap();
        assert!(resp.settings.privacy_mode);
        drop(svc);
        let svc2 = test_service(paths).unwrap();
        assert!(svc2.settings().privacy_mode);
    }

    #[test]
    fn neon_theme_persists() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::with_data_dir(dir.path().join("data"));
        let svc = test_service(paths.clone()).unwrap();
        let resp = svc
            .update_settings(&SettingsPatch {
                theme: Some(yd_core::ThemePreference::Neon),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(resp.settings.theme, yd_core::ThemePreference::Neon);
        drop(svc);
        let svc2 = test_service(paths).unwrap();
        assert_eq!(svc2.settings().theme, yd_core::ThemePreference::Neon);
        assert_eq!(svc2.settings().theme.label(), "тёмная неон");
    }

    #[test]
    fn notify_sound_settings_validate_and_persist() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::with_data_dir(dir.path().join("data"));
        let svc = test_service(paths.clone()).unwrap();
        let s = svc.settings();
        assert!(
            s.notify_sound_complete,
            "звук завершения включён по умолчанию"
        );
        assert!(s.notify_sound_error, "звук ошибки включён по умолчанию");
        assert!(s.notify_sound_file_complete.is_none());
        assert!(s.notify_sound_file_error.is_none());

        // Ошибка в файле звука не должна менять остальные поля из того же патча.
        let err = svc
            .update_settings(&SettingsPatch {
                notify_sound_complete: Some(false),
                notify_sound_file_complete: Some(PathBuf::from("relative\\sound.wav")),
                ..Default::default()
            })
            .unwrap_err();
        assert!(matches!(err, CoreError::InvalidInput(_)));
        assert!(svc.settings().notify_sound_complete);

        let txt = dir.path().join("sound.txt");
        std::fs::write(&txt, b"not audio").unwrap();
        let err = svc
            .update_settings(&SettingsPatch {
                notify_sound_file_complete: Some(txt),
                ..Default::default()
            })
            .unwrap_err();
        assert!(matches!(err, CoreError::InvalidInput(_)));

        let missing = dir.path().join("missing.wav");
        let err = svc
            .update_settings(&SettingsPatch {
                notify_sound_file_complete: Some(missing),
                ..Default::default()
            })
            .unwrap_err();
        assert!(matches!(err, CoreError::InvalidInput(_)));

        let parent = dir.path().join("sub").join("..").join("pling.wav");
        let err = svc
            .update_settings(&SettingsPatch {
                notify_sound_file_complete: Some(parent),
                ..Default::default()
            })
            .unwrap_err();
        assert!(matches!(err, CoreError::InvalidInput(_)));

        let wav = dir.path().join("pling.wav");
        std::fs::write(&wav, b"RIFF\x24\x00\x00\x00WAVEfmt ").unwrap();
        let resp = svc
            .update_settings(&SettingsPatch {
                notify_sound_complete: Some(false),
                notify_sound_error: Some(true),
                notify_sound_file_complete: Some(wav.clone()),
                ..Default::default()
            })
            .unwrap();
        assert!(!resp.settings.notify_sound_complete);
        assert!(resp.settings.notify_sound_error);
        assert_eq!(
            resp.settings.notify_sound_file_complete.as_deref(),
            Some(wav.as_path())
        );

        drop(svc);
        let svc2 = test_service(paths).unwrap();
        assert!(!svc2.settings().notify_sound_complete);
        assert!(svc2.settings().notify_sound_error);
        assert_eq!(
            svc2.settings().notify_sound_file_complete.as_deref(),
            Some(wav.as_path())
        );

        // Пустой путь возвращает системный звук.
        let resp = svc2
            .update_settings(&SettingsPatch {
                notify_sound_file_complete: Some(PathBuf::new()),
                ..Default::default()
            })
            .unwrap();
        assert!(resp.settings.notify_sound_file_complete.is_none());
    }

    #[test]
    fn notify_sound_accepts_supported_audio_formats() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::with_data_dir(dir.path().join("data"));
        let svc = test_service(paths).unwrap();

        for ext in yd_core::settings::supported_notify_sound_extensions() {
            let path = dir.path().join(format!("tone.{ext}"));
            std::fs::write(&path, b"sound").unwrap();
            let resp = svc
                .update_settings(&SettingsPatch {
                    notify_sound_file_error: Some(path.clone()),
                    ..Default::default()
                })
                .unwrap();
            assert_eq!(
                resp.settings.notify_sound_file_error.as_deref(),
                Some(path.as_path()),
                "формат {ext} должен приниматься"
            );
        }

        let upper = dir.path().join("TONE.MP3");
        std::fs::write(&upper, b"sound").unwrap();
        let resp = svc
            .update_settings(&SettingsPatch {
                notify_sound_file_error: Some(upper.clone()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(
            resp.settings.notify_sound_file_error.as_deref(),
            Some(upper.as_path()),
            "расширение должно сравниваться без учёта регистра"
        );

        let unsupported = dir.path().join("tone.opus");
        std::fs::write(&unsupported, b"sound").unwrap();
        let err = svc
            .update_settings(&SettingsPatch {
                notify_sound_file_error: Some(unsupported),
                ..Default::default()
            })
            .unwrap_err();
        assert!(
            matches!(err, CoreError::InvalidInput(_)),
            "неподдерживаемый формат должен отклоняться"
        );
    }

    #[test]
    fn mcp_settings_default_off_and_paths_validate() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::with_data_dir(dir.path().join("data"));
        let svc = test_service(paths.clone()).unwrap();
        let s = svc.settings_response();
        assert!(!s.settings.mcp_enabled, "MCP по умолчанию выключен");
        assert!(!s.settings.mcp_allow_write);
        assert!(s.settings.mcp_allowed_paths.is_empty());

        let err = svc
            .update_settings(&SettingsPatch {
                mcp_allowed_paths: Some(vec![std::path::PathBuf::from("relative\\dir")]),
                ..Default::default()
            })
            .unwrap_err();
        assert!(matches!(err, CoreError::InvalidInput(_)));

        let (bad_parent, abs_a, abs_b) = if cfg!(windows) {
            (
                std::path::PathBuf::from("D:\\Render\\..\\Windows"),
                std::path::PathBuf::from("D:\\Render"),
                std::path::PathBuf::from("d:\\render"),
            )
        } else {
            (
                std::path::PathBuf::from("/tmp/Render/../Other"),
                std::path::PathBuf::from("/tmp/DiskorustRender"),
                std::path::PathBuf::from("/tmp/diskorustrender"),
            )
        };

        let err = svc
            .update_settings(&SettingsPatch {
                mcp_allowed_paths: Some(vec![bad_parent]),
                ..Default::default()
            })
            .unwrap_err();
        assert!(matches!(err, CoreError::InvalidInput(_)));

        let resp = svc
            .update_settings(&SettingsPatch {
                mcp_enabled: Some(true),
                mcp_allow_write: Some(true),
                mcp_allowed_paths: Some(vec![abs_a.clone(), abs_b]),
                ..Default::default()
            })
            .unwrap();
        assert!(resp.settings.mcp_enabled);
        assert!(resp.settings.mcp_allow_write);
        assert_eq!(resp.settings.mcp_allowed_paths.len(), 1);

        drop(svc);
        let svc2 = test_service(paths).unwrap();
        let s2 = svc2.settings();
        assert!(s2.mcp_enabled);
        assert!(s2.mcp_allow_write);
        assert_eq!(s2.mcp_allowed_paths.len(), 1);
        assert_eq!(s2.mcp_allowed_paths[0], abs_a);
    }

    #[test]
    fn newer_settings_schema_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::with_data_dir(dir.path().join("data"));
        {
            let svc = test_service(paths.clone()).unwrap();
            // Настройки «из будущей версии»: схема больше поддерживаемой.
            let mut s = svc.settings();
            s.schema_version = yd_core::settings::SETTINGS_SCHEMA_VERSION + 1;
            svc.store()
                .set_setting(SETTINGS_KEY, &serde_json::to_string(&s).unwrap())
                .unwrap();
        }
        let err = test_service(paths)
            .err()
            .expect("новая схема настроек должна отклоняться");
        assert!(err.to_string().contains("более новой версией"), "{err}");
    }

    #[test]
    fn task_detail_page_returns_window_and_total() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::with_data_dir(dir.path().join("data"));
        let svc = test_service(paths).unwrap();
        let task = Task {
            id: "pg1".into(),
            kind: yd_core::TaskKind::Download,
            status: yd_core::TaskStatus::Paused,
            source: yd_core::TaskSource::PublicLink {
                url: "https://disk.yandex.ru/d/pg".into(),
                public_key: "pg".into(),
            },
            title: None,
            dest_dir: std::path::PathBuf::from("C:/tmp"),
            total_files: 5,
            done_files: 0,
            total_bytes: 500,
            done_bytes: 0,
            skipped_files: 0,
            skipped_bytes: 0,
            error: None,
            created_at: 1,
            updated_at: 1,
            options: yd_core::TaskOptions::default(),
            auto_rescan_enabled: false,
            auto_rescan_interval_minutes: yd_core::AUTO_RESCAN_DEFAULT_MINUTES,
            auto_rescan_next_at: None,
            active_ms: 0,
            active_bytes: 0,
        };
        svc.store().upsert_task(&task).unwrap();
        let files: Vec<yd_core::FileEntry> = (0..5)
            .map(|i| yd_core::FileEntry {
                task_id: "pg1".into(),
                idx: i,
                remote_path: format!("/f{i}.bin"),
                local_rel: std::path::PathBuf::from(format!("f{i}.bin")),
                size: 100,
                md5: None,
                sha256: None,
                mrcloud_hash: None,
                local_mtime_ms: None,
                status: yd_core::FileStatus::Pending,
                bytes_done: 0,
                error: None,
            })
            .collect();
        svc.store().replace_files("pg1", &files).unwrap();

        let d = svc.task_detail_page("pg1", false, 0, 2).unwrap();
        assert_eq!((d.total, d.offset, d.limit), (5, 0, 2));
        assert_eq!(
            d.files.iter().map(|f| f.idx).collect::<Vec<_>>(),
            vec![0, 1]
        );
        let d = svc.task_detail_page("pg1", false, 2, 2).unwrap();
        assert_eq!(
            d.files.iter().map(|f| f.idx).collect::<Vec<_>>(),
            vec![2, 3]
        );
        // Без окна — весь список (совместимость).
        let d = svc.task_detail("pg1", false).unwrap();
        assert_eq!(d.files.len(), 5);
        assert_eq!(d.total, 5);
        // «Все» на задаче без пропущенных — без ошибок.
        svc.unskip_all_files("pg1").unwrap();
    }

    #[test]
    fn existing_account_auth_method_is_inferred_from_token_meta() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let paths = AppPaths::with_data_dir(&data);
        let svc = AppService::with_options(paths.clone(), None, false).unwrap();
        // Без токена способ не угадываем.
        assert_eq!(svc.backfill_auth_method(), None);

        // Вход по коду оставил метаданные с refresh-токеном → «code».
        svc.api.set_token(Some("token-code".into()));
        *svc.token_meta.write().unwrap() = TokenMeta {
            refresh_token: Some("refresh-1".into()),
            expires_at: Some(1_900_000_000),
            refreshed_at: Some(1_800_000_000),
        };
        assert_eq!(svc.backfill_auth_method(), Some("code"));
        assert_eq!(svc.settings().account_auth_method.as_deref(), Some("code"));
        assert_eq!(svc.backfill_auth_method(), None);
        drop(svc);

        // Способ сохранился в базе и читается после перезапуска.
        let svc = AppService::with_options(paths, None, false).unwrap();
        assert_eq!(svc.settings().account_auth_method.as_deref(), Some("code"));
        assert_eq!(
            svc.settings_response()
                .settings
                .account_auth_method
                .as_deref(),
            Some("code")
        );
    }

    #[test]
    fn existing_manual_token_is_inferred_as_manual_method() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let svc = AppService::with_options(AppPaths::with_data_dir(&data), None, false).unwrap();
        svc.api.set_token(Some("token-manual".into()));
        *svc.token_meta.write().unwrap() = TokenMeta::default();
        assert_eq!(svc.backfill_auth_method(), Some("token"));
        assert_eq!(svc.settings().account_auth_method.as_deref(), Some("token"));
    }

    #[test]
    fn token_refresh_schedule_is_before_expiry_and_every_80_days() {
        let now = 1_000_000u64;
        assert!(!token_needs_refresh(&TokenMeta::default(), now));
        let fresh = TokenMeta {
            refresh_token: Some("rt".into()),
            expires_at: Some(now + 90 * 24 * 3600),
            refreshed_at: Some(now),
        };
        assert!(!token_needs_refresh(&fresh, now + 10));
        // До истечения меньше недели — пора обновлять.
        assert!(token_needs_refresh(
            &fresh,
            now + 90 * 24 * 3600 - 6 * 24 * 3600
        ));
        // Прошло 80 дней с последнего обновления — пора обновлять, даже если срок ещё далёк.
        let far = TokenMeta {
            expires_at: Some(now + 400 * 24 * 3600),
            ..fresh.clone()
        };
        assert!(!token_needs_refresh(&far, now + 79 * 24 * 3600));
        assert!(token_needs_refresh(&far, now + 80 * 24 * 3600));
        // Есть refresh-токен, но нет сроков — обновляем один раз.
        let unknown = TokenMeta {
            refresh_token: Some("rt".into()),
            expires_at: None,
            refreshed_at: None,
        };
        assert!(token_needs_refresh(&unknown, now));
    }

    #[tokio::test]
    async fn token_check_network_error_is_not_bad_token() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::with_data_dir(dir.path().join("data"));
        // Закрытый порт: ошибка соединения (не ответ Яндекса о токене).
        let svc =
            AppService::with_options(paths, Some("http://127.0.0.1:1".into()), false).unwrap();
        let err = svc.set_token("some-token").await.unwrap_err();
        assert!(
            !matches!(&err, ApiError::Api { code, .. } if code == "BadToken"),
            "сетевая ошибка не должна выглядеть как неверный токен: {err}"
        );
        assert!(
            matches!(err, ApiError::Http(_)),
            "ожидали сетевую ошибку: {err}"
        );
    }

    #[test]
    fn google_api_key_is_set_cleared_and_never_returned() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::with_data_dir(dir.path().join("data"));
        let svc = AppService::with_options(paths, None, false).unwrap();
        assert!(!svc.google_api_key_set());
        assert!(!svc.settings_response().google_api_key_set);

        let resp = svc
            .update_settings(&SettingsPatch {
                google_api_key: Some("  AIzaTestKey123  ".into()),
                ..Default::default()
            })
            .unwrap();
        assert!(resp.google_api_key_set);
        assert!(svc.google_api_key_set());
        let raw = serde_json::to_string(&resp).unwrap();
        assert!(!raw.contains("AIzaTestKey123"), "ключ утёк в ответ API");

        let err = svc
            .update_settings(&SettingsPatch {
                google_api_key: Some("bad key".into()),
                ..Default::default()
            })
            .unwrap_err();
        assert!(err.to_string().contains("пробелы"));
        assert!(svc.google_api_key_set());

        let resp = svc
            .update_settings(&SettingsPatch {
                google_api_key: Some(String::new()),
                ..Default::default()
            })
            .unwrap();
        assert!(!resp.google_api_key_set);
        assert!(!svc.google_api_key_set());

        // Ошибка в другом поле патча не должна оставлять ключ применённым.
        let err = svc
            .update_settings(&SettingsPatch {
                google_api_key: Some("AIzaShouldNotStick".into()),
                max_active_tasks: Some(0),
                ..Default::default()
            })
            .unwrap_err();
        assert!(err.to_string().contains("max_active_tasks"));
        assert!(
            !svc.google_api_key_set(),
            "ключ Google сохранился при ошибке валидации патча"
        );
    }

    #[test]
    fn invalid_settings_patch_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::with_data_dir(dir.path().join("data"));
        let svc = AppService::with_options(paths, None, false).unwrap();
        let before_concurrency = svc.settings().concurrency;
        let before_max = svc.settings().max_active_tasks;
        let err = svc
            .update_settings(&SettingsPatch {
                concurrency: Some(4),
                max_active_tasks: Some(99),
                ..Default::default()
            })
            .unwrap_err();
        assert!(err.to_string().contains("max_active_tasks"));
        assert_eq!(
            svc.settings().concurrency,
            before_concurrency,
            "частично применённый патч изменил настройки в памяти"
        );
        assert_eq!(svc.settings().max_active_tasks, before_max);
        assert_eq!(svc.engine().concurrency(), before_concurrency);
    }
}
