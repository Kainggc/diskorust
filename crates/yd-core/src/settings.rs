use crate::paths::fs_path;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Расположение файлов приложения.
///
/// - Если задана переменная окружения `DISKORUST_DATA_DIR` — используется она.
/// - На Windows по умолчанию портативно: `state.db`, `control.json`, `logs\`
///   лежат в папке с программой (рядом с `diskorust.exe`).
/// - На macOS по умолчанию: `~/Library/Application Support/Diskorust` (чтобы
///   `.app`-бандл оставался неизменным для подписи, а GUI, CLI и MCP находили
///   один и тот же `control.json`); при наличии маркера `diskorust.portable`
///   или `state.db` рядом с бинарём вне `.app` работает портативный режим.
#[derive(Clone, Debug)]
pub struct AppPaths {
    pub data_dir: PathBuf,
}

impl AppPaths {
    /// Папка с исполняемым файлом (где лежит программа).
    fn exe_dir() -> Option<PathBuf> {
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf))
    }

    /// Проверяет, находится ли бинарь внутри macOS `.app`-бандла
    /// (`.../Diskorust.app/Contents/MacOS`).
    #[cfg_attr(windows, allow(dead_code))]
    pub(crate) fn is_macos_app_bundle_dir(dir: &Path) -> bool {
        let Some(macos) = dir.file_name().and_then(|s| s.to_str()) else {
            return false;
        };
        if macos != "MacOS" {
            return false;
        }
        let Some(contents) = dir.parent() else {
            return false;
        };
        if contents.file_name().and_then(|s| s.to_str()) != Some("Contents") {
            return false;
        }
        contents
            .parent()
            .and_then(|p| p.extension())
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("app"))
    }

    /// Старый каталог данных (до портативного режима) — для одноразового переноса.
    pub fn legacy_dir() -> Option<PathBuf> {
        let base = directories::BaseDirs::new()?;
        let dir = base.data_dir().join("YaDiskRust");
        if dir.is_dir() { Some(dir) } else { None }
    }

    /// Пути по умолчанию (`DISKORUST_DATA_DIR` имеет приоритет на всех ОС).
    pub fn resolve() -> Self {
        if let Ok(dir) = std::env::var("DISKORUST_DATA_DIR") {
            let dir = dir.trim();
            if !dir.is_empty() {
                return Self {
                    data_dir: PathBuf::from(dir),
                };
            }
        }
        #[cfg(windows)]
        {
            let dir = Self::exe_dir()
                .or_else(|| std::env::current_dir().ok())
                .unwrap_or_else(|| PathBuf::from("."));
            Self { data_dir: dir }
        }
        #[cfg(not(windows))]
        {
            if let Some(exe_dir) = Self::exe_dir()
                && !Self::is_macos_app_bundle_dir(&exe_dir)
                && (exe_dir.join("diskorust.portable").exists()
                    || exe_dir.join("state.db").exists())
            {
                return Self { data_dir: exe_dir };
            }
            let dir = directories::BaseDirs::new()
                .map(|b| {
                    let name = if cfg!(target_os = "macos") {
                        "Diskorust"
                    } else {
                        "diskorust"
                    };
                    b.data_dir().join(name)
                })
                .or_else(Self::exe_dir)
                .or_else(|| std::env::current_dir().ok())
                .unwrap_or_else(|| PathBuf::from("."));
            Self { data_dir: dir }
        }
    }

    /// Явные пути (для тестов и нестандартного размещения).
    pub fn with_data_dir(dir: impl Into<PathBuf>) -> Self {
        Self {
            data_dir: dir.into(),
        }
    }

    pub fn db_path(&self) -> PathBuf {
        self.data_dir.join("state.db")
    }

    pub fn control_json(&self) -> PathBuf {
        self.data_dir.join("control.json")
    }

    pub fn logs_dir(&self) -> PathBuf {
        self.data_dir.join("logs")
    }

    pub fn ensure_dirs(&self) -> std::io::Result<()> {
        self.migrate_legacy();
        std::fs::create_dir_all(fs_path(&self.data_dir))?;
        std::fs::create_dir_all(fs_path(&self.logs_dir()))?;
        Ok(())
    }

    /// Одноразовый перенос данных из старого `%APPDATA%\YaDiskRust`, если в
    /// папке с программой ещё нет `state.db` (лучшее старание, ошибки не
    /// считаются фатальными). `control.json` не переносится — он от старого
    /// запущенного процесса.
    pub fn migrate_legacy(&self) {
        let Some(old) = Self::legacy_dir() else {
            return;
        };
        if old == self.data_dir || std::fs::metadata(fs_path(&self.db_path())).is_ok() {
            return;
        }
        let _ = std::fs::create_dir_all(fs_path(&self.data_dir));
        {
            let name = "state.db";
            let src = old.join(name);
            if std::fs::metadata(fs_path(&src))
                .map(|m| m.is_file())
                .unwrap_or(false)
            {
                let dst = self.data_dir.join(name);
                if std::fs::metadata(fs_path(&dst)).is_err()
                    && std::fs::rename(fs_path(&src), fs_path(&dst)).is_err()
                    && std::fs::copy(fs_path(&src), fs_path(&dst)).is_ok()
                {
                    let _ = std::fs::remove_file(fs_path(&src));
                }
            }
        }
        let old_logs = old.join("logs");
        if std::fs::metadata(fs_path(&old_logs))
            .map(|m| m.is_dir())
            .unwrap_or(false)
        {
            let new_logs = self.logs_dir();
            let _ = std::fs::create_dir_all(fs_path(&new_logs));
            if let Ok(rd) = std::fs::read_dir(fs_path(&old_logs)) {
                for e in rd.flatten() {
                    let dst = new_logs.join(e.file_name());
                    if std::fs::metadata(fs_path(&dst)).is_err() {
                        let _ = std::fs::rename(e.path(), fs_path(&dst));
                    }
                }
            }
        }
    }

    pub fn db_path_for(root: &Path) -> PathBuf {
        root.join("state.db")
    }
}

/// Тема оформления интерфейса. Хранится в настройках (`state.db`), чтобы
/// выбранная тема переживала перезапуск и обновление программы.
/// Ключи `serde` (`light`/`mint`/`dark`/`neon`) не меняются при переименовании
/// отображаемых названий тем — старые `state.db` остаются совместимыми.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ThemePreference {
    #[default]
    Light,
    /// Вторая светлая тема — «Светлая мята» (ключ `mint`): холодный белый фон,
    /// мятный акцент, глубокий бирюзовый и графит, красный для ошибок.
    Mint,
    Dark,
    /// Тёмная тема «Тёмная неон» (ключ `neon`): графитовые поверхности,
    /// яркий бирюзовый и яркий розовый акценты.
    Neon,
}

impl ThemePreference {
    pub fn is_dark(self) -> bool {
        matches!(self, Self::Dark | Self::Neon)
    }

    pub fn is_mint(self) -> bool {
        matches!(self, Self::Mint)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Light => "светлая",
            Self::Mint => "светлая мята",
            Self::Dark => "тёмная",
            Self::Neon => "тёмная неон",
        }
    }
}

/// Формат показа размеров: гигабайты или мегабайты (выбор в «Настройках»).
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ByteFormat {
    /// ГБ; значения меньше 1 ГБ показываются в МБ, чтобы не было «0.00 ГБ».
    #[default]
    Gb,
    Mb,
}

impl ByteFormat {
    /// Для общего счётчика прогресса (скачано / осталось / объём задачи).
    pub fn format_counter(self, n: u64) -> String {
        let gib = n as f64 / (1024.0 * 1024.0 * 1024.0);
        match self {
            ByteFormat::Gb if n >= 1024 * 1024 * 1024 => format!("{gib:.2} ГБ"),
            _ => format!("{:.1} МБ", n as f64 / (1024.0 * 1024.0)),
        }
    }

    /// Для размеров отдельных файлов.
    pub fn format_size(self, n: u64) -> String {
        let mib = n as f64 / (1024.0 * 1024.0);
        let gib = mib / 1024.0;
        match self {
            ByteFormat::Gb if n >= 1024 * 1024 * 1024 => format!("{gib:.2} ГБ"),
            ByteFormat::Gb if n >= 1024 * 1024 => format!("{mib:.1} МБ"),
            _ if n >= 1024 * 1024 => format!("{mib:.1} МБ"),
            _ if n >= 1024 => format!("{:.1} КБ", n as f64 / 1024.0),
            _ => format!("{n} Б"),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ByteFormat::Gb => "ГБ",
            ByteFormat::Mb => "МБ",
        }
    }
}

pub fn default_total_format() -> ByteFormat {
    ByteFormat::Mb
}

pub fn default_files_format() -> ByteFormat {
    ByteFormat::Gb
}

/// Версия схемы настроек (JSON в таблице `settings`). При изменении схемы
/// увеличивать: старая версия программы откажется читать более новые
/// настройки, а не потеряет незнакомые поля при перезаписи.
pub const SETTINGS_SCHEMA_VERSION: u32 = 1;

/// Расширения файлов звука уведомлений, которые умеет проигрывать GUI.
/// Само декодирование идёт через `rodio` + `symphonia` (WAV/MP3/OGG-Vorbis/
/// FLAC/M4A/AAC), поэтому формат определяется по содержимому файла.
pub const NOTIFY_SOUND_EXTENSIONS: [&str; 6] = ["wav", "mp3", "ogg", "flac", "m4a", "aac"];

/// Расширения файлов звука уведомлений на macOS (включая нативные AIFF/CAF
/// через `afplay`, например из `/System/Library/Sounds`).
#[cfg(target_os = "macos")]
const NOTIFY_SOUND_EXTENSIONS_MACOS: [&str; 9] = [
    "wav", "mp3", "ogg", "flac", "m4a", "aac", "aiff", "aif", "caf",
];

/// Поддерживаемые расширения звуков уведомлений на текущей платформе.
pub fn supported_notify_sound_extensions() -> &'static [&'static str] {
    #[cfg(target_os = "macos")]
    {
        &NOTIFY_SOUND_EXTENSIONS_MACOS
    }
    #[cfg(not(target_os = "macos"))]
    {
        &NOTIFY_SOUND_EXTENSIONS
    }
}

fn default_settings_schema() -> u32 {
    SETTINGS_SCHEMA_VERSION
}

/// Глобальные настройки (хранятся в таблице `settings`).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct AppSettings {
    /// Версия схемы настроек (см. `SETTINGS_SCHEMA_VERSION`).
    #[serde(default = "default_settings_schema")]
    pub schema_version: u32,
    /// Одновременных загрузок файлов по умолчанию.
    pub concurrency: usize,
    /// Сколько задач скачивания/выгрузки одновременно активны (1–8; по
    /// умолчанию 2). Остальные ждут в очереди (`Queued`).
    #[serde(default = "default_max_active_tasks")]
    pub max_active_tasks: usize,
    /// Тема оформления (по умолчанию светлая; выбор сохраняется в базе).
    #[serde(default)]
    pub theme: ThemePreference,
    /// Проверять хэши после скачивания.
    pub verify_after_download: bool,
    /// Оставлять `.part` после отмены задачи.
    pub keep_part_on_cancel: bool,
    /// Сохранять корневую папку публичной ссылки.
    pub preserve_root_folder: bool,
    /// Перезаписывать файлы на Диске при выгрузке.
    pub overwrite_uploads: bool,
    /// Показывать зону drag-n-drop в левой панели (выгрузка на Яндекс.Диск);
    /// при выключении перетаскивание файлов в окно тоже отключено.
    #[serde(default = "default_true")]
    pub show_drop_zone: bool,
    /// Папка скачивания по умолчанию; `None` — «Загрузки\Diskorust».
    #[serde(default)]
    pub default_dest_dir: Option<PathBuf>,
    /// Единицы общего счётчика прогресса (по умолчанию МБ — цифры заметнее).
    #[serde(default = "default_total_format")]
    pub total_format: ByteFormat,
    /// Единицы размеров файлов в списке файлов (по умолчанию ГБ).
    #[serde(default = "default_files_format")]
    pub files_format: ByteFormat,
    /// Журнал в нижней панели развёрнут (по умолчанию свёрнут; состояние
    /// запоминается между запусками).
    #[serde(default)]
    pub log_open: bool,
    /// ClientID приложения Яндекс OAuth (для входа по коду — device flow).
    #[serde(default)]
    pub oauth_client_id: Option<String>,
    /// Секрет приложения Яндекс OAuth (если включён в кабинете OAuth).
    /// В `state.db` НЕ записывается: секрет хранится в диспетчере учётных
    /// данных Windows (как токен). Поле читается из старых баз для переноса
    /// при запуске и живёт в памяти для входа по коду.
    #[serde(default, skip_serializing)]
    pub oauth_client_secret: Option<String>,
    /// Идентификатор устройства для device flow (генерируется один раз).
    #[serde(default)]
    pub oauth_device_id: Option<String>,
    /// Каким способом подключён аккаунт: `"code"` — вход по коду, `"token"` — токен вручную.
    #[serde(default)]
    pub account_auth_method: Option<String>,
    /// Проверять обновления на GitHub при запуске программы.
    #[serde(default = "default_true")]
    pub check_updates_on_start: bool,
    /// Время последней проверки обновлений (мс Unix) — автопроверка не чаще раза в сутки.
    #[serde(default)]
    pub last_update_check: Option<i64>,
    /// Разрешить проверке подключения отправлять публичный IP на сторонний
    /// сервис ipwho.is (гео: страна/город/провайдер). По умолчанию выкл.
    #[serde(default)]
    pub netcheck_external_geo: bool,
    /// MCP-сервер разрешён (по умолчанию выкл.; включается в «Настройках» → «MCP»).
    #[serde(default)]
    pub mcp_enabled: bool,
    /// MCP-серверу разрешены изменяющие инструменты (режим `--allow-write`).
    #[serde(default)]
    pub mcp_allow_write: bool,
    /// Дополнительные локальные папки, внутри которых MCP разрешено
    /// скачивать/читать при выгрузке (кроме папки загрузок по умолчанию).
    #[serde(default)]
    pub mcp_allowed_paths: Vec<PathBuf>,
    /// Разрешить MCP любые локальные папки (список разрешённых не ограничивает).
    #[serde(default)]
    pub mcp_allow_all_paths: bool,
    /// Звуковое уведомление при успешном завершении задачи.
    #[serde(default = "default_true")]
    pub notify_sound_complete: bool,
    /// Звуковое уведомление при ошибке задачи.
    #[serde(default = "default_true")]
    pub notify_sound_error: bool,
    /// Свой файл звука (WAV/MP3/OGG/FLAC/M4A/AAC) при успешном завершении задачи;
    /// None — системный звук.
    #[serde(default)]
    pub notify_sound_file_complete: Option<PathBuf>,
    /// Свой файл звука (WAV/MP3/OGG/FLAC/M4A/AAC) при ошибке задачи;
    /// None — системный звук.
    #[serde(default)]
    pub notify_sound_file_error: Option<PathBuf>,
    /// Показывать IP в полоске подключения (правый клик по журналу).
    #[serde(default)]
    pub show_ip: bool,
    /// Общий лимит скорости скачивания/выгрузки, КБ/с (0 — без ограничения).
    #[serde(default)]
    pub speed_limit_kbps: u32,
    /// Размер окна (ширина, px), запоминается автоматически.
    #[serde(default)]
    pub ui_window_width: Option<u32>,
    /// Размер окна (высота, px).
    #[serde(default)]
    pub ui_window_height: Option<u32>,
    /// Ширина левой панели задач, px.
    #[serde(default)]
    pub ui_left_panel_width: Option<u32>,
    /// Высота развёрнутого журнала, px.
    #[serde(default)]
    pub ui_log_height: Option<u32>,
    /// Режим конфиденциальности для скриншотов: подменять в интерфейсе
    /// названия задач, ссылки, пути, имена файлов/папок, IP/гео, аккаунт
    /// и путь к MCP нейтральными подписями (данные не меняются).
    #[serde(default)]
    pub privacy_mode: bool,
}

fn default_true() -> bool {
    true
}

fn default_max_active_tasks() -> usize {
    DEFAULT_MAX_ACTIVE_TASKS
}

pub const DEFAULT_CONCURRENCY: usize = 16;
/// Значение по умолчанию и границы настройки одновременно активных задач.
pub const DEFAULT_MAX_ACTIVE_TASKS: usize = 2;
pub const MAX_ACTIVE_TASKS_LIMIT: usize = 8;

/// Показ лимита скорости в Мбит/с по значению в Кбит/с (0 — без ограничения).
pub fn speed_limit_mbps(kbps: u32) -> String {
    if kbps == 0 {
        return "0".to_string();
    }
    let s = format!("{:.3}", kbps as f64 / 1000.0);
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// Подпись лимита скорости: «без ограничения» или «12.5 Мбит/с».
pub fn speed_limit_label(kbps: u32) -> String {
    if kbps == 0 {
        "без ограничения".to_string()
    } else {
        format!("{} Мбит/с", speed_limit_mbps(kbps))
    }
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            schema_version: SETTINGS_SCHEMA_VERSION,
            concurrency: DEFAULT_CONCURRENCY,
            max_active_tasks: DEFAULT_MAX_ACTIVE_TASKS,
            theme: ThemePreference::Light,
            verify_after_download: true,
            keep_part_on_cancel: true,
            preserve_root_folder: true,
            overwrite_uploads: false,
            show_drop_zone: true,
            default_dest_dir: None,
            total_format: default_total_format(),
            files_format: default_files_format(),
            log_open: false,
            oauth_client_id: None,
            oauth_client_secret: None,
            oauth_device_id: None,
            account_auth_method: None,
            check_updates_on_start: true,
            last_update_check: None,
            netcheck_external_geo: false,
            mcp_enabled: false,
            mcp_allow_write: false,
            mcp_allowed_paths: Vec::new(),
            mcp_allow_all_paths: false,
            notify_sound_complete: true,
            notify_sound_error: true,
            notify_sound_file_complete: None,
            notify_sound_file_error: None,
            show_ip: false,
            speed_limit_kbps: 0,
            ui_window_width: None,
            ui_window_height: None,
            ui_left_panel_width: None,
            ui_log_height: None,
            privacy_mode: false,
        }
    }
}

impl AppSettings {
    /// Действующая папка скачивания по умолчанию: явно заданная или
    /// «Загрузки\Diskorust» в профиле пользователя.
    pub fn default_download_dir(&self) -> PathBuf {
        if let Some(d) = &self.default_dest_dir {
            return d.clone();
        }
        directories::UserDirs::new()
            .and_then(|u| u.download_dir().map(|d| d.join("Diskorust")))
            .unwrap_or_else(|| {
                std::env::current_dir()
                    .unwrap_or_default()
                    .join("Diskorust")
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_format_gb_and_mb() {
        use ByteFormat::*;
        let g: u64 = 3 * 1024 * 1024 * 1024;
        assert_eq!(Gb.format_counter(g), "3.00 ГБ");
        assert_eq!(Mb.format_counter(g), "3072.0 МБ");
        assert_eq!(Gb.format_counter(500 * 1024 * 1024), "500.0 МБ");
        assert_eq!(Gb.format_size(g), "3.00 ГБ");
        assert_eq!(Mb.format_size(g), "3072.0 МБ");
        assert_eq!(Mb.format_size(433 * 1024 * 1024), "433.0 МБ");
        assert_eq!(Mb.format_size(86_527), "84.5 КБ");
        assert_eq!(Mb.format_size(512), "512 Б");
    }

    #[test]
    fn theme_preference_serde_and_labels() {
        use ThemePreference::*;
        assert_eq!(serde_json::to_string(&Light).unwrap(), "\"light\"");
        assert_eq!(serde_json::to_string(&Mint).unwrap(), "\"mint\"");
        assert_eq!(serde_json::to_string(&Dark).unwrap(), "\"dark\"");
        assert_eq!(serde_json::to_string(&Neon).unwrap(), "\"neon\"");
        assert_eq!(
            serde_json::from_str::<ThemePreference>("\"light\"").unwrap(),
            Light
        );
        assert_eq!(
            serde_json::from_str::<ThemePreference>("\"mint\"").unwrap(),
            Mint
        );
        assert_eq!(
            serde_json::from_str::<ThemePreference>("\"dark\"").unwrap(),
            Dark
        );
        assert_eq!(
            serde_json::from_str::<ThemePreference>("\"neon\"").unwrap(),
            Neon
        );
        assert_eq!(Light.label(), "светлая");
        assert_eq!(Mint.label(), "светлая мята");
        assert_eq!(Dark.label(), "тёмная");
        assert_eq!(Neon.label(), "тёмная неон");
        assert!(!Mint.is_dark() && Mint.is_mint());
        assert!(Dark.is_dark() && !Dark.is_mint());
        assert!(Neon.is_dark() && !Neon.is_mint());
    }

    #[test]
    fn explicit_default_dir_wins_over_user_downloads() {
        let mut s = AppSettings {
            default_dest_dir: Some(PathBuf::from("D:/Загрузки")),
            ..Default::default()
        };
        assert_eq!(s.default_download_dir(), PathBuf::from("D:/Загрузки"));
        s.default_dest_dir = None;
        assert!(s.default_download_dir().ends_with("Diskorust"));
    }

    #[test]
    fn detects_macos_app_bundle_dir() {
        assert!(AppPaths::is_macos_app_bundle_dir(Path::new(
            "/Applications/Diskorust.app/Contents/MacOS"
        )));
        assert!(!AppPaths::is_macos_app_bundle_dir(Path::new(
            "/Users/test/diskorust/target/release"
        )));
        assert!(!AppPaths::is_macos_app_bundle_dir(Path::new(
            "/Applications/Diskorust/Contents/MacOS"
        )));
    }
}
