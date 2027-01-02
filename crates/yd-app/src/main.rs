//! `yd-app` — GUI на Rust + GPUI (`gpui-kit 1.2`): окно по утверждённому
//! макету C «мастер-деталь» (список задач слева, детали справа), светлая и
//! тёмная темы, выбор папки (поле + «Папкой по умолчанию»), проверка
//! подключения (страна/IP/провайдер — видно, идёт ли трафик через VPN).
//!
//! GUI владеет `AppService` (store + движок) и контрольным HTTP-API:
//! при старте поднимается loopback-сервер и пишется `control.json`, чтобы
//! `diskorust-mcp` и `diskorust-cli` (CLI) могли подключаться к запущенному приложению.

// В release-сборке окно без консольного окна (в debug консоль остаётся для логов).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod snapshot;
mod sound;
mod startup;
mod theme;
mod ui_chrome;
mod ui_detail;
mod ui_master;
mod ui_modals;
mod ui_settings;
mod ui_upload;
mod util;

mod prelude {
    pub(crate) use gpui_kit::component::button::{
        Button, ButtonCustomVariant, ButtonVariants as _,
    };
    pub(crate) use gpui_kit::component::checkbox::Checkbox;
    pub(crate) use gpui_kit::component::input::{Input, InputEvent, InputState};
    pub(crate) use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
    pub(crate) use gpui_kit::component::progress::Progress;
    pub(crate) use gpui_kit::component::{Icon, Sizable as _};
    pub(crate) use gpui_kit::component::{
        ResizableState, Theme, ThemeMode, h_resizable, resizable_panel,
    };
    pub(crate) use gpui_kit::*;
    pub(crate) use std::cell::Cell;
    pub(crate) use std::collections::{HashMap, HashSet};
    pub(crate) use std::path::PathBuf;
    pub(crate) use std::rc::Rc;
    pub(crate) use std::sync::{Arc, Mutex};
    pub(crate) use std::time::{Duration, Instant};
    pub(crate) use yd_api::{ConnectionInfo, DiskInfo};
    pub(crate) use yd_core::{
        AppPaths, ByteFormat, FileStatus, Task, TaskKind, TaskStatus, ThemePreference,
    };
    pub(crate) use yd_service::{
        AppService, ControlServer, CreateDownloadRequest, CreateUploadRequest, DeviceState,
        PublicLink, QueueStatus, SettingsPatch, TaskDetail, UpdateStatus,
    };
}

use crate::prelude::*;
use crate::snapshot::*;
use crate::theme::*;
use crate::util::*;

#[cfg(target_os = "macos")]
gpui_kit::actions!(diskorust, [Quit, CloseWindow]);

/// Слот результата фонового запроса об аккаунте.
type AccountSlot = Arc<Mutex<Option<Result<Option<DiskInfo>, String>>>>;
/// Слот результата фонового листинга папки на Диске: (путь, подпапки).
type UploadRemoteSlot = Arc<Mutex<Option<(String, Result<Vec<String>, String>)>>>;
/// Слот результата фоновой публикации: (id задачи, ссылки или ошибка).
type PublishSlot = Arc<Mutex<Option<(String, Result<Vec<PublicLink>, String>)>>>;
/// Слот результата фоновой операции с идентификатором задачи.
type TaskOpSlot = Arc<Mutex<Option<(String, Result<(), String>)>>>;

struct Root {
    svc: Arc<AppService>,
    rt: tokio::runtime::Handle,
    url_input: Entity<InputState>,
    /// Папка, выбранная для текущей загрузки через «Другая папка…» (None — по умолчанию).
    dest_choice: Option<PathBuf>,
    /// Настройка «проверять хэши при скачивании» (общая, из AppSettings).
    verify_setting: bool,
    /// Настройка «перезаписывать существующие файлы при выгрузке» (из AppSettings).
    overwrite_uploads_setting: bool,
    /// Показывать зону drag-n-drop в левой панели (из AppSettings).
    show_drop_zone: bool,
    /// Звук при успешном завершении задачи.
    notify_sound_complete_setting: bool,
    /// Звук при ошибке задачи.
    notify_sound_error_setting: bool,
    /// Свой файл звука при завершении задачи (None — системный звук).
    notify_sound_file_complete_setting: Option<PathBuf>,
    /// Свой файл звука при ошибке задачи (None — системный звук).
    notify_sound_file_error_setting: Option<PathBuf>,
    /// Статусы задач в прошлом снимке — для звука при завершении/ошибке.
    task_status_seen: HashMap<String, TaskStatus>,
    /// Сейчас играет звук уведомления (показывать «Выключить звук»).
    sound_playing: bool,
    /// Настройка «гео проверки подключения через ipwho.is» (из AppSettings).
    netcheck_geo_setting: bool,
    /// Режим конфиденциальности для скриншотов (подменяет чувствительные данные).
    privacy_mode: bool,
    /// Курсор над строкой «Одновременных загрузок» (всплывающая подсказка).
    conc_hover: bool,
    /// Текущее значение настройки «одновременных загрузок» (из AppSettings).
    concurrency_setting: usize,
    /// Максимум одновременно активных задач (из AppSettings).
    max_tasks_setting: usize,
    /// Курсор над строкой переключателя проверки хэшей (для подсказки).
    verify_hover: bool,
    tasks: Vec<Task>,
    /// Снимок очереди: лимит, активные и ожидающие задачи.
    queue: QueueStatus,
    selected: Option<String>,
    detail: Option<TaskDetail>,
    speed: Option<SpeedCalc>,
    /// Скорости активных файлов выбранной задачи (idx → скорость).
    file_speed: HashMap<u32, FileSpeed>,
    /// Подтверждение удаления: (id задачи, название, удалить ли файлы) — модалка.
    confirm_delete: Option<(String, String, bool)>,
    /// Подтверждение «Запустить сейчас» для задачи из очереди: (id, название).
    confirm_start_now: Option<(String, String)>,
    /// Журнал действий (новые записи сверху).
    log: Vec<LogEntry>,
    /// Развёрнут ли журнал внизу окна.
    log_open: bool,
    /// Открыта строка переименования задачи (для `rename_target`).
    rename_open: bool,
    rename_target: Option<String>,
    rename_input: Entity<InputState>,
    /// `None` — идёт проверка; `Some(Ok)` / `Some(Err)` — результат.
    conn: Arc<Mutex<Option<Result<ConnectionInfo, String>>>>,
    /// Сообщения от фоновых операций (попадают в журнал при следующем тике).
    pending_msg: Arc<Mutex<Vec<String>>>,
    default_dir: PathBuf,
    /// Единицы общего счётчика прогресса (ГБ/МБ).
    total_fmt: ByteFormat,
    /// Единицы размеров файлов в списке (ГБ/МБ).
    files_fmt: ByteFormat,
    /// Показывать ли IP в плашке «Подключение к ЯД» (ПКМ → «Показать IP»).
    show_ip: Rc<Cell<bool>>,
    /// Общий лимит скорости, КБ/с (0 — без ограничения).
    speed_limit_setting: u32,
    /// Поле «Лимит скорости» в настройках.
    speed_input: Entity<InputState>,
    /// Высота развёрнутого журнала, px (запоминается между запусками).
    log_height: f32,
    /// Активное перетаскивание верхней границы журнала: (мышь Y, высота на старте).
    log_drag: Option<(f32, f32)>,
    /// Последний увиденный размер окна (для автосохранения после паузы).
    pending_window_size: Option<(u32, u32)>,
    window_size_dirty_at: Option<Instant>,
    /// Последний сохранённый размер окна.
    window_size_saved: (u32, u32),
    /// Ширина левой панели задач, px.
    left_panel_width: f32,
    /// Открыт ли оверлей «Настройки».
    settings_open: bool,
    /// Активная вкладка «Настроек».
    settings_tab: SettingsTab,
    /// Окно «Настройки»: смещение от центра по X и отступ сверху по Y.
    /// Сохраняется между вкладками/открытиями — верх не прыгает.
    settings_offset_x: f32,
    settings_offset_y: f32,
    /// Начало перетаскивания окна «Настройки»: (мышь X, мышь Y, offset X, offset Y).
    settings_drag: Option<(f32, f32, f32, f32)>,
    /// Было ли движение при перетаскивании (чтобы клик после drag не закрыл окно).
    settings_dragged: bool,
    /// Поле «Папка по умолчанию» в «Настройках».
    settings_dir_input: Entity<InputState>,
    /// Поле «Одновременных загрузок» в настройках.
    conc_input: Entity<InputState>,
    /// Поле «Одновременно активных задач» в настройках.
    max_tasks_input: Entity<InputState>,
    /// Поле «каждые N минут» автопроверки в детали задачи.
    auto_min_input: Entity<InputState>,
    /// Для какой задачи сейчас в поле введён интервал автопроверки.
    auto_min_task: Option<String>,
    /// Вкладка MCP: включение, режим записи, разрешённые папки.
    mcp_enabled_setting: bool,
    mcp_allow_write_setting: bool,
    mcp_allowed_paths_setting: Vec<PathBuf>,
    mcp_allow_all_paths_setting: bool,
    mcp_path_input: Entity<InputState>,
    /// Состояние подвижного разделителя между списком задач и деталью.
    resizable_state: Entity<ResizableState>,
    /// Результат выбора папки в системном диалоге (заполняется из фонового потока).
    browsed: Arc<Mutex<Option<(PickKind, PathBuf)>>>,
    /// Поле ввода OAuth-токена Яндекс.Диска в «Настройках».
    token_input: Entity<InputState>,
    /// Поля ClientID и Client secret приложения OAuth (вход по коду).
    oauth_id_input: Entity<InputState>,
    oauth_secret_input: Entity<InputState>,
    /// Поле API-ключа Google Диска в «Настройках» → «Подключение».
    google_key_input: Entity<InputState>,
    /// Вход по коду: состояние, флаги опроса и слоты фоновых запросов.
    device_state: Option<DeviceState>,
    device_polling: bool,
    device_last_poll: Option<std::time::Instant>,
    device_start_slot: Arc<Mutex<Option<Result<DeviceState, String>>>>,
    device_status_slot: Arc<Mutex<Option<Result<DeviceState, String>>>>,
    /// Результат фонового запроса об аккаунте: Ok(Some) — подключён, Ok(None) — нет токена.
    account_slot: AccountSlot,
    account_connected: bool,
    /// Токен сохранён (в памяти/диспетчере учётных данных Windows).
    account_token_present: bool,
    account_info: Option<DiskInfo>,
    account_err: Option<String>,
    /// Развёрнута ли в «Настройках» инструкция «Как получить токен?».
    token_help_open: bool,
    /// Открыто окно «Возможности без подключения».
    offline_help_open: bool,
    /// Открыто окно «Как получить API-ключ Google Диска?».
    google_help_open: bool,
    /// Прокрутка инструкции по ключу Google (сброс при открытии).
    google_help_scroll: ScrollHandle,
    /// Свёрнутые папки в списке файлов: ключ `"<task_id>|<путь>"`.
    collapsed_dirs: HashSet<String>,
    /// Раскрытые секции окна «Как подключить аккаунт?»: 1 — приложение,
    /// 2 — вариант 1 (код), 3 — вариант 2 (токен), 4 — безопасность.
    help_sec: [bool; 4],
    /// Открыто окно «Выгрузка на Диск».
    upload_open: bool,
    /// Выбранные локальные файлы/папки (чипы в окне выгрузки).
    upload_picks: Vec<PathBuf>,
    /// Выбранная папка на Диске (куда выгружаем).
    upload_dest: String,
    /// Текущая папка в браузере папок на Диске.
    upload_cur_dir: String,
    /// Раскрыт ли браузер папок на Диске.
    upload_picker_open: bool,
    /// Подпапки текущей папки на Диске (None — ещё грузятся).
    upload_folders: Option<Vec<String>>,
    /// Ошибка загрузки списка папок (нет токена, сеть).
    upload_folders_err: Option<String>,
    /// Показано ли поле «новая папка».
    upload_new_open: bool,
    /// Поле названия новой папки.
    upload_new_input: Entity<InputState>,
    /// Чекбокс «Перезаписывать существующие файлы на Диске».
    upload_overwrite: bool,
    /// Результат системного диалога выбора файлов/папки для выгрузки.
    upload_browse: Arc<Mutex<Option<Vec<PathBuf>>>>,
    /// Результат фонового листинга папки на Диске: (путь, подпапки).
    upload_remote_slot: UploadRemoteSlot,
    /// Развёрнут ли список папок на Диске (увеличенная высота окна выбора).
    upload_folders_big: bool,
    /// Скорость задач в списке: id → (прошлые байты, время, байт/с).
    list_spec: HashMap<String, (u64, Instant, f64)>,
    /// Публичные ссылки выгруженных задач: id → ссылки.
    public_links: HashMap<String, Vec<PublicLink>>,
    /// Результат фоновой публикации: (id задачи, ссылки или ошибка).
    publish_slot: PublishSlot,
    /// Результат фонового снятия с публикации: (id, результат).
    unpublish_slot: TaskOpSlot,
    /// Результат фонового создания папки на Диске: (путь, результат).
    upload_mkdir_slot: TaskOpSlot,
    /// Настройка «проверять обновления при запуске».
    updates_on_start: bool,
    /// Результат последней проверки обновлений (None — ещё не проверяли).
    update_result: Option<Result<UpdateStatus, String>>,
    /// Идёт ли фоновая проверка обновлений.
    update_checking: bool,
    /// Автопроверка при запуске уже запускалась в этой сессии.
    auto_update_done: bool,
    /// Слот фоновой проверки обновлений.
    update_slot: Arc<Mutex<Option<Result<UpdateStatus, String>>>>,
    /// Общий выбор (какая задача в детали) — читает фоновый поток снимков.
    selected_shared: Arc<Mutex<Option<String>>>,
    /// Слот готового снимка (задачи + деталь + флаги) от фонового потока.
    snap_slot: Arc<Mutex<Option<UiSnapshot>>>,
    /// Будильник фонового потока снимков (обновить снимок пораньше).
    snap_tx: tokio::sync::mpsc::UnboundedSender<()>,
    /// Флаги задач для ПКМ-меню (из снимка).
    task_flags: HashMap<String, TaskFlags>,
    /// Сколько файлов выбранной задачи запрашивать у детали (окно).
    detail_window: u32,
    /// Окно детали, которое использует фоновый поток снимков.
    window_shared: Arc<Mutex<u32>>,
    /// Задачи, для которых уже запускалась разовая починка счётчиков пропущенных.
    skip_checked: HashSet<String>,
}

impl Root {
    pub(crate) fn new(
        svc: Arc<AppService>,
        rt: tokio::runtime::Handle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let settings = svc.settings();
        let default_dir = settings.default_download_dir();
        let verify_setting = settings.verify_after_download;
        let overwrite_uploads_setting = settings.overwrite_uploads;
        let show_drop_zone = settings.show_drop_zone;
        let notify_sound_complete_setting = settings.notify_sound_complete;
        let notify_sound_error_setting = settings.notify_sound_error;
        let notify_sound_file_complete_setting = settings.notify_sound_file_complete.clone();
        let notify_sound_file_error_setting = settings.notify_sound_file_error.clone();
        let netcheck_geo_setting = settings.netcheck_external_geo;
        let privacy_mode = settings.privacy_mode;
        let log_open = settings.log_open;
        let total_fmt = settings.total_format;
        let files_fmt = settings.files_format;
        let concurrency_setting = settings.concurrency;
        let max_tasks_setting = settings.max_active_tasks;
        let updates_on_start = settings.check_updates_on_start;
        let mcp_enabled_setting = settings.mcp_enabled;
        let mcp_allow_write_setting = settings.mcp_allow_write;
        let mcp_allowed_paths_setting = settings.mcp_allowed_paths.clone();
        let mcp_allow_all_paths_setting = settings.mcp_allow_all_paths;
        let show_ip_initial = settings.show_ip;
        let speed_limit_setting = settings.speed_limit_kbps;
        let log_height = settings.ui_log_height.unwrap_or(150).clamp(80, 600) as f32;
        let left_panel_width = settings.ui_left_panel_width.unwrap_or(360).clamp(240, 680) as f32;
        let window_size_saved = (
            settings.ui_window_width.unwrap_or(0),
            settings.ui_window_height.unwrap_or(0),
        );
        let oauth_id_val = settings.oauth_client_id.clone().unwrap_or_default();
        let oauth_secret_val = settings.oauth_client_secret.clone().unwrap_or_default();

        let url_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Публичная ссылка (Яндекс.Диск, Mail.ru, Google Диск)")
        });
        // Enter в поле ссылки = нажать «Скачать».
        cx.subscribe_in(
            &url_input,
            window,
            |this, _input, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.on_add(window, cx);
                }
            },
        )
        .detach();
        let mut public_links: HashMap<String, Vec<PublicLink>> = HashMap::new();
        if let Ok(all) = svc.stored_public_links_all() {
            for (id, links) in all {
                public_links.insert(id, links);
            }
        }
        let settings_dir_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(if cfg!(windows) {
                "Полный путь к папке, например D:\\Диск\\Загрузки"
            } else {
                "Полный путь к папке, например /Users/you/Downloads/Diskorust"
            })
        });
        let conc_input = cx.new(|cx| InputState::new(window, cx).placeholder("от 1 до 128"));
        let max_tasks_input = cx.new(|cx| InputState::new(window, cx).placeholder("от 1 до 8"));
        let speed_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("0 — без ограничения"));
        let speed_initial = yd_core::settings::speed_limit_mbps(speed_limit_setting);
        speed_input.update(cx, |st, cx| st.set_value(speed_initial, window, cx));
        cx.subscribe_in(
            &speed_input,
            window,
            |this, _input, ev: &InputEvent, _w, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.apply_speed_limit(cx);
                }
            },
        )
        .detach();
        let auto_min_input = cx.new(|cx| InputState::new(window, cx).placeholder("1–1440"));
        auto_min_input.update(cx, |st, cx| st.set_value("15", window, cx));
        cx.subscribe_in(
            &auto_min_input,
            window,
            |this, _input, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.apply_auto_interval(window, cx);
                }
            },
        )
        .detach();
        let mcp_path_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(if cfg!(windows) {
                "Полный путь к папке, например D:\\Render"
            } else {
                "Полный путь к папке, например /Users/you/Render"
            })
        });
        conc_input.update(cx, |st, cx| {
            st.set_value(settings.concurrency.to_string(), window, cx)
        });
        max_tasks_input.update(cx, |st, cx| {
            st.set_value(settings.max_active_tasks.to_string(), window, cx)
        });
        // Enter в поле «Одновременных загрузок» = нажать «Сохранить».
        cx.subscribe_in(
            &conc_input,
            window,
            |this, _input, ev: &InputEvent, _w, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.apply_concurrency(cx);
                }
            },
        )
        .detach();
        cx.subscribe_in(
            &max_tasks_input,
            window,
            |this, _input, ev: &InputEvent, _w, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.apply_max_active_tasks(cx);
                }
            },
        )
        .detach();
        let rename_input = cx.new(|cx| InputState::new(window, cx).placeholder("Название задачи"));
        let upload_new_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Название новой папки"));
        let token_input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("OAuth-токен Яндекс.Диска (право «Доступ к Диску»)")
        });
        let oauth_id_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("ClientID приложения с oauth.yandex.ru")
        });
        oauth_id_input.update(cx, |st, cx| st.set_value(oauth_id_val, window, cx));
        let oauth_secret_input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("Client secret (если включён в приложении)")
        });
        oauth_secret_input.update(cx, |st, cx| st.set_value(oauth_secret_val, window, cx));
        let google_key_input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("API-ключ Google Диска (AIza…)")
        });
        let resizable_state = cx.new(|_| ResizableState::default());
        let selected_shared: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let window_shared: Arc<Mutex<u32>> = Arc::new(Mutex::new(DETAIL_WINDOW));
        let snap_slot: Arc<Mutex<Option<UiSnapshot>>> = Arc::new(Mutex::new(None));
        let (snap_tx, snap_rx) = tokio::sync::mpsc::unbounded_channel::<()>();
        let sound_rx = crate::sound::subscribe();

        let mut root = Self {
            svc,
            rt,
            url_input,
            dest_choice: None,
            verify_setting,
            overwrite_uploads_setting,
            show_drop_zone,
            notify_sound_complete_setting,
            notify_sound_error_setting,
            notify_sound_file_complete_setting,
            notify_sound_file_error_setting,
            task_status_seen: HashMap::new(),
            sound_playing: false,
            netcheck_geo_setting,
            privacy_mode,
            conc_hover: false,
            concurrency_setting,
            max_tasks_setting,
            verify_hover: false,
            tasks: Vec::new(),
            queue: QueueStatus::default(),
            selected: None,
            detail: None,
            speed: None,
            file_speed: HashMap::new(),
            confirm_delete: None,
            confirm_start_now: None,
            log: Vec::new(),
            log_open,
            rename_open: false,
            rename_target: None,
            rename_input,
            conn: Arc::new(Mutex::new(None)),
            pending_msg: Arc::new(Mutex::new(Vec::new())),
            default_dir,
            total_fmt,
            files_fmt,
            show_ip: Rc::new(Cell::new(show_ip_initial)),
            speed_limit_setting,
            speed_input,
            log_height,
            log_drag: None,
            pending_window_size: None,
            window_size_dirty_at: None,
            window_size_saved,
            left_panel_width,
            settings_open: false,
            settings_tab: SettingsTab::General,
            settings_offset_x: 0.0,
            settings_offset_y: 48.0,
            settings_drag: None,
            settings_dragged: false,
            settings_dir_input,
            conc_input,
            max_tasks_input,
            auto_min_input,
            auto_min_task: None,
            mcp_enabled_setting,
            mcp_allow_write_setting,
            mcp_allowed_paths_setting,
            mcp_allow_all_paths_setting,
            mcp_path_input,
            resizable_state,
            browsed: Arc::new(Mutex::new(None)),
            token_input,
            oauth_id_input,
            oauth_secret_input,
            google_key_input,
            device_state: None,
            device_polling: false,
            device_last_poll: None,
            device_start_slot: Arc::new(Mutex::new(None)),
            device_status_slot: Arc::new(Mutex::new(None)),
            account_slot: Arc::new(Mutex::new(None)),
            account_connected: false,
            account_token_present: false,
            account_info: None,
            account_err: None,
            token_help_open: false,
            offline_help_open: false,
            google_help_open: false,
            google_help_scroll: ScrollHandle::default(),
            collapsed_dirs: HashSet::new(),
            help_sec: [true, true, false, false],
            upload_open: false,
            upload_picks: Vec::new(),
            upload_dest: "/".to_string(),
            upload_cur_dir: "/".to_string(),
            upload_picker_open: false,
            upload_folders: None,
            upload_folders_err: None,
            upload_new_open: false,
            upload_new_input,
            upload_overwrite: false,
            upload_browse: Arc::new(Mutex::new(None)),
            upload_remote_slot: Arc::new(Mutex::new(None)),
            upload_folders_big: false,
            list_spec: HashMap::new(),
            public_links,
            publish_slot: Arc::new(Mutex::new(None)),
            unpublish_slot: Arc::new(Mutex::new(None)),
            upload_mkdir_slot: Arc::new(Mutex::new(None)),
            updates_on_start,
            update_result: None,
            update_checking: false,
            auto_update_done: false,
            update_slot: Arc::new(Mutex::new(None)),
            selected_shared,
            snap_slot,
            snap_tx,
            task_flags: HashMap::new(),
            detail_window: DETAIL_WINDOW,
            window_shared,
            skip_checked: HashSet::new(),
        };
        // Фоновый поток снимков: redb (задачи, файлы выбранной задачи) читается
        // вне UI-потока; UI раз в тик забирает готовый снимок.
        {
            let svc_w = root.svc.clone();
            let rt_w = root.rt.clone();
            let sel_w = root.selected_shared.clone();
            let win_w = root.window_shared.clone();
            let slot_w = root.snap_slot.clone();
            std::thread::spawn(move || snapshot_loop(svc_w, rt_w, sel_w, win_w, slot_w, snap_rx));
        }
        let _ = root.snap_tx.send(());
        root.refresh();
        root.request_connection();
        root.request_account();
        // Запоминаем размер окна после паузы в перетаскивании/изменении.
        cx.observe_window_bounds(window, |this, window, cx| {
            let sz = window.viewport_size();
            let w = f32::from(sz.width).round().max(1.0) as u32;
            let h = f32::from(sz.height).round().max(1.0) as u32;
            if w >= 640
                && h >= 480
                && this.window_size_saved != (w, h)
                && this.pending_window_size != Some((w, h))
            {
                this.pending_window_size = Some((w, h));
                this.window_size_dirty_at = Some(Instant::now());
                cx.notify();
            }
        })
        .detach();

        // Тикер: 4 раза в секунду обновляет снимки задач из движка
        // и подставляет путь, выбранный в диалоге «Выбор папки».
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                if this
                    .update_in(cx, |this, window, cx| {
                        this.apply_browsed(window, cx);
                        this.refresh();
                        this.flush_window_size();
                        this.apply_publish(cx);
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();

        // Слушатель состояния звука: кнопка «Выключить звук» в шапке должна
        // появляться и исчезать сразу по началу/окончанию воспроизведения,
        // а не ждать тикера 250 мс.
        let mut sound_rx = sound_rx;
        cx.spawn_in(window, async move |this, cx| {
            while let Some(playing) = sound_rx.recv().await {
                if this
                    .update_in(cx, |this, _window, cx| {
                        this.sound_playing = playing;
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();

        root
    }

    /// Сохранить размер окна, если пользователь перестал его менять.
    pub(crate) fn flush_window_size(&mut self) {
        if let (Some(size), Some(at)) = (self.pending_window_size, self.window_size_dirty_at) {
            if at.elapsed() < Duration::from_millis(600) {
                return;
            }
            self.pending_window_size = None;
            self.window_size_dirty_at = None;
            if self.window_size_saved == size {
                return;
            }
            self.window_size_saved = size;
            let svc = self.svc.clone();
            self.rt.spawn(async move {
                let _ = svc.update_settings(&SettingsPatch {
                    ui_window_width: Some(size.0),
                    ui_window_height: Some(size.1),
                    ..Default::default()
                });
            });
        }
    }

    /// Сохранить высоту журнала после перетаскивания его границы.
    pub(crate) fn save_log_height(&mut self) {
        let h = self.log_height.round().clamp(80.0, 600.0) as u32;
        let svc = self.svc.clone();
        self.rt.spawn(async move {
            let _ = svc.update_settings(&SettingsPatch {
                ui_log_height: Some(h),
                ..Default::default()
            });
        });
    }

    /// Переключить показ IP в полоске подключения и запомнить выбор.
    pub(crate) fn toggle_show_ip(&mut self, cx: &mut Context<Self>) {
        let v = !self.show_ip.get();
        self.show_ip.set(v);
        let svc = self.svc.clone();
        self.rt.spawn(async move {
            let _ = svc.update_settings(&SettingsPatch {
                show_ip: Some(v),
                ..Default::default()
            });
        });
        cx.notify();
    }

    /// Нейтральное имя задачи для режима конфиденциальности («Задача 1»…).
    pub(crate) fn privacy_task_label(&self, id: &str) -> String {
        self.tasks
            .iter()
            .position(|t| t.id == id)
            .map(|i| format!("Задача {}", i + 1))
            .unwrap_or_else(|| "Задача".to_string())
    }

    /// Добавить запись в журнал внизу окна (ошибки подсвечиваются красным).
    pub(crate) fn push_log(&mut self, text: impl Into<String>) {
        let text = text.into();
        let error = text.starts_with("Ошибка")
            || text.starts_with("Не удалось")
            || text.starts_with("Токен не принят")
            || text.contains("не создана");
        self.log.insert(
            0,
            LogEntry {
                time: startup::format_local_hms(),
                text,
                error,
            },
        );
        if self.log.len() > 500 {
            self.log.truncate(500);
        }
    }

    /// Сглаженная скорость каждой активной задачи для строки в списке (байт/с).
    pub(crate) fn update_list_speeds(&mut self) {
        let now = Instant::now();
        let mut next: HashMap<String, (u64, Instant, f64)> = HashMap::new();
        for t in &self.tasks {
            if !t.status.is_active() {
                continue;
            }
            let bps = match self.list_spec.get(&t.id) {
                Some((last, at, bps)) => {
                    let dt = now.duration_since(*at).as_secs_f64();
                    if dt > 0.0 {
                        let inst = t.done_bytes.saturating_sub(*last) as f64 / dt;
                        if inst == 0.0 {
                            *bps
                        } else if *bps == 0.0 {
                            inst
                        } else {
                            0.6 * *bps + 0.4 * inst
                        }
                    } else {
                        *bps
                    }
                }
                None => 0.0,
            };
            next.insert(t.id.clone(), (t.done_bytes, now, bps));
        }
        self.list_spec = next;
    }

    pub(crate) fn refresh(&mut self) {
        // Снимок задач/деталей от фонового потока: UI-поток диск (redb) не читает.
        let mut finished_ok = false;
        let mut finished_err = false;
        let snap = self.snap_slot.lock().unwrap().take();
        if let Some(s) = snap {
            let mut seen = HashMap::with_capacity(s.tasks.len());
            for t in &s.tasks {
                if let Some(prev) = self.task_status_seen.get(&t.id)
                    && *prev != t.status
                {
                    match t.status {
                        TaskStatus::Completed => finished_ok = true,
                        TaskStatus::Failed => finished_err = true,
                        _ => {}
                    }
                }
                seen.insert(t.id.clone(), t.status);
            }
            self.task_status_seen = seen;
            self.tasks = s.tasks;
            self.queue = s.queue;
            self.task_flags = s.flags;
            if s.selected == self.selected {
                self.detail = s.detail;
            }
        }
        let msgs: Vec<String> = {
            let mut g = self.pending_msg.lock().unwrap();
            g.drain(..).collect()
        };
        for m in msgs {
            self.push_log(m);
        }
        if let Some(res) = self.account_slot.lock().unwrap().take() {
            match res {
                Ok(opt) => {
                    self.account_connected = opt.is_some();
                    self.account_info = opt;
                    self.account_err = None;
                }
                Err(e) => self.account_err = Some(e),
            }
        }
        self.account_token_present = self.svc.token_present();
        let st = self.svc.settings();
        self.default_dir = st.default_download_dir();
        self.total_fmt = st.total_format;
        self.files_fmt = st.files_format;
        self.verify_setting = st.verify_after_download;
        self.overwrite_uploads_setting = st.overwrite_uploads;
        self.show_drop_zone = st.show_drop_zone;
        self.notify_sound_complete_setting = st.notify_sound_complete;
        self.notify_sound_error_setting = st.notify_sound_error;
        self.notify_sound_file_complete_setting = st.notify_sound_file_complete.clone();
        self.notify_sound_file_error_setting = st.notify_sound_file_error.clone();
        self.netcheck_geo_setting = st.netcheck_external_geo;
        self.show_ip.set(st.show_ip);
        self.privacy_mode = st.privacy_mode;
        self.concurrency_setting = st.concurrency;
        self.max_tasks_setting = st.max_active_tasks;
        self.speed_limit_setting = st.speed_limit_kbps;
        let saved_w = st.ui_window_width.unwrap_or(0);
        let saved_h = st.ui_window_height.unwrap_or(0);
        if self.window_size_saved == (0, 0) {
            self.window_size_saved = (saved_w, saved_h);
        }
        if let Some(w) = st.ui_left_panel_width {
            self.left_panel_width = w.clamp(240, 680) as f32;
        }
        self.updates_on_start = st.check_updates_on_start;
        self.mcp_enabled_setting = st.mcp_enabled;
        self.mcp_allow_write_setting = st.mcp_allow_write;
        self.mcp_allowed_paths_setting = st.mcp_allowed_paths.clone();
        self.mcp_allow_all_paths_setting = st.mcp_allow_all_paths;
        let play_error = finished_err && self.notify_sound_error_setting;
        let play_complete = finished_ok && self.notify_sound_complete_setting && !play_error;
        if play_error {
            crate::sound::play_notification(true, self.notify_sound_file_error_setting.as_deref());
        } else if play_complete {
            crate::sound::play_notification(
                false,
                self.notify_sound_file_complete_setting.as_deref(),
            );
        }
        // Результат фоновой проверки обновлений.
        let ures = self.update_slot.lock().unwrap().take();
        if let Some(res) = ures {
            self.update_checking = false;
            match &res {
                Ok(u) if u.has_update => {
                    self.push_log(format!("Доступно обновление {}: {}", u.latest, u.url))
                }
                Ok(u) => self.push_log(format!(
                    "Проверка обновлений: у вас последняя версия ({}).",
                    u.current
                )),
                Err(e) => self.push_log(format!("Проверка обновлений не удалась: {e}")),
            }
            self.update_result = Some(res);
        }
        // Автопроверка при запуске — не чаще раза в сутки, если включена в настройках.
        if !self.auto_update_done {
            self.auto_update_done = true;
            if self.updates_on_start {
                let now = now_ms();
                let due = st
                    .last_update_check
                    .map(|t| now - t > 24 * 3600 * 1000)
                    .unwrap_or(true);
                if due {
                    self.spawn_update_check();
                }
            }
        }
        // Автовыбор первой задачи — в UI-потоке, по уже готовому снимку.
        if self.selected.is_none()
            && let Some(t) = self.tasks.first()
        {
            self.selected = Some(t.id.clone());
            self.sync_selected_and_wake();
        }
        if let Some(id) = self.selected.clone()
            && self.detail.is_none()
            && !self.tasks.iter().any(|t| t.id == id)
        {
            // Задачу удалили — снимаем выбор.
            self.selected = None;
            self.sync_selected_and_wake();
        }
        // Разовая починка счётчиков пропущенных у задач, сохранённых до их
        // появления (в фоне, не в UI-потоке): обновлённую задачу подхватит снимок.
        for t in &self.tasks {
            if t.kind == TaskKind::Upload
                || t.status.is_active()
                || matches!(t.status, TaskStatus::Queued | TaskStatus::Scanning)
            {
                continue;
            }
            if self.skip_checked.insert(t.id.clone()) {
                let svc = self.svc.clone();
                let tid = t.id.clone();
                let tx = self.snap_tx.clone();
                self.rt.spawn_blocking(move || {
                    let _ = svc.repair_skipped_counters(&tid);
                    let _ = tx.send(());
                });
            }
        }
        self.update_speed();
        self.update_file_speeds();
        self.update_list_speeds();
        // Результат системного диалога «Выбрать файлы…/папку…» для выгрузки.
        if let Some(paths) = self.upload_browse.lock().unwrap().take() {
            for p in paths {
                if !self.upload_picks.contains(&p) {
                    self.upload_picks.push(p);
                }
            }
        }
        // Результат листинга папки на Диске (только для текущей папки браузера).
        let rem = self.upload_remote_slot.lock().unwrap().take();
        if let Some((dir, res)) = rem
            && dir == self.upload_cur_dir
        {
            match res {
                Ok(dirs) => {
                    self.upload_folders = Some(dirs);
                    self.upload_folders_err = None;
                }
                Err(e) => {
                    self.upload_folders = None;
                    self.upload_folders_err = Some(e);
                }
            }
        }
        // Результат создания папки на Диске: заходим в неё и грузим список.
        let mk = self.upload_mkdir_slot.lock().unwrap().take();
        if let Some((dir, res)) = mk {
            match res {
                Ok(()) => {
                    self.upload_new_open = false;
                    self.upload_cur_dir = dir.clone();
                    self.upload_picker_open = true;
                    self.upload_folders = None;
                    self.upload_folders_err = None;
                    self.request_upload_dir(&dir);
                    self.push_log(format!("Папка создана на Диске: {dir}"));
                }
                Err(e) => self.push_log(format!("Ошибка: не удалось создать папку: {e}")),
            }
        }
        // Вход по коду: старт, результат опроса, периодический опрос статуса.
        let taken = self.device_start_slot.lock().unwrap().take();
        if let Some(res) = taken {
            match res {
                Ok(st) => {
                    self.device_polling = true;
                    self.device_last_poll = Some(std::time::Instant::now());
                    self.push_log(format!(
                        "Откройте {} и введите код: {}",
                        st.verification_url
                            .as_deref()
                            .unwrap_or("https://oauth.yandex.ru/device"),
                        st.user_code.as_deref().unwrap_or("—")
                    ));
                    self.device_state = Some(st);
                }
                Err(e) => {
                    self.device_polling = false;
                    self.push_log(format!("Ошибка: не удалось начать вход по коду: {e}"));
                }
            }
        }
        let taken = self.device_status_slot.lock().unwrap().take();
        if let Some(res) = taken {
            match res {
                Ok(st) => match st.state.as_str() {
                    "done" => {
                        self.device_polling = false;
                        self.push_log(
                            st.message
                                .clone()
                                .unwrap_or_else(|| "Аккаунт подключён.".into()),
                        );
                        self.device_state = Some(st);
                        self.request_account();
                        self.token_help_open = false;
                    }
                    "error" => {
                        self.device_polling = false;
                        self.push_log(format!(
                            "Ошибка входа по коду: {}",
                            st.message.clone().unwrap_or_else(|| "не удалось".into())
                        ));
                        self.device_state = Some(st);
                    }
                    _ => self.device_state = Some(st),
                },
                Err(e) => {
                    self.device_polling = false;
                    self.push_log(format!("Ошибка опроса входа по коду: {e}"));
                }
            }
        }
        if self.device_polling
            && self
                .device_last_poll
                .map(|t0| t0.elapsed().as_millis() >= 1000)
                .unwrap_or(true)
        {
            self.device_last_poll = Some(std::time::Instant::now());
            let st = self.svc.device_state();
            *self.device_status_slot.lock().unwrap() = Some(Ok(st));
        }
    }

    /// Пересчитать сглаженную скорость по приращению скачанных байт.
    pub(crate) fn update_speed(&mut self) {
        let Some(d) = &self.detail else {
            return;
        };
        let id = d.task.id.clone();
        let bytes = d.task.done_bytes;
        let active = d.task.status == TaskStatus::Running;
        let now = Instant::now();
        match &mut self.speed {
            Some(s) if s.task_id == id => {
                let dt = now.duration_since(s.at).as_secs_f64();
                if dt >= 0.15 {
                    let delta = bytes.saturating_sub(s.last_bytes) as f64;
                    let inst = delta / dt;
                    s.bps = 0.35 * inst + 0.65 * s.bps;
                    if !active {
                        s.bps = 0.0;
                    }
                    s.last_bytes = bytes;
                    s.at = now;
                }
            }
            _ => {
                self.speed = Some(SpeedCalc {
                    task_id: id,
                    last_bytes: bytes,
                    at: now,
                    bps: 0.0,
                });
            }
        }
    }

    /// Пересчитать скорости активных файлов по приращению их байт.
    pub(crate) fn update_file_speeds(&mut self) {
        let Some(d) = &self.detail else {
            self.file_speed.clear();
            return;
        };
        let now = Instant::now();
        // Только активные файлы (их не больше, чем потоков).
        let active: Vec<(u32, u64, FileStatus)> = d
            .files
            .iter()
            .filter(|f| {
                matches!(
                    f.status,
                    FileStatus::Downloading | FileStatus::Uploading | FileStatus::Verifying
                )
            })
            .map(|f| (f.idx, f.bytes_done, f.status))
            .collect();
        self.file_speed
            .retain(|idx, _| active.iter().any(|(i, _, _)| i == idx));
        for (idx, bytes, st) in active {
            let e = self.file_speed.entry(idx).or_insert(FileSpeed {
                last_bytes: bytes,
                at: now,
                bps: 0.0,
            });
            let dt = now.duration_since(e.at).as_secs_f64();
            if dt >= 0.15 {
                let inst = bytes.saturating_sub(e.last_bytes) as f64 / dt;
                e.bps = 0.35 * inst + 0.65 * e.bps;
                if st == FileStatus::Verifying {
                    e.bps = 0.0;
                }
                e.last_bytes = bytes;
                e.at = now;
            }
        }
    }

    /// Текущая скорость выбранной задачи в Мбит/с; `None` — задача не качает.
    pub(crate) fn speed_mbits(&self) -> Option<f64> {
        let d = self.detail.as_ref()?;
        // Текущая скорость — только при реальной передаче (Running); в
        // очереди, при обходе и проверке хэшей показываем «—».
        if d.task.status != TaskStatus::Running {
            return None;
        }
        let s = self.speed.as_ref()?;
        if s.task_id != d.task.id {
            return None;
        }
        Some(s.bps * 8.0 / 1_000_000.0)
    }

    /// Открыть ссылку в браузере по умолчанию.
    pub(crate) fn open_url(&mut self, url: String, cx: &mut Context<Self>) {
        if !url.starts_with("https://") && !url.starts_with("http://") {
            return;
        }
        #[cfg(windows)]
        let _ = std::process::Command::new("explorer.exe").arg(&url).spawn();
        #[cfg(target_os = "macos")]
        cx.open_url(&url);
        #[cfg(all(not(windows), not(target_os = "macos")))]
        let _ = std::process::Command::new("xdg-open").arg(&url).spawn();
        cx.notify();
    }

    /// Начать переименование задачи: поле заполняется текущим названием.
    pub(crate) fn open_rename(
        &mut self,
        id: String,
        title: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.rename_input
            .update(cx, |st, cx| st.set_value(title, window, cx));
        self.rename_target = Some(id);
        self.rename_open = true;
        cx.notify();
    }

    pub(crate) fn on_rename_save(
        &mut self,
        _: &ClickEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.rename_target.clone() else {
            return;
        };
        let text = self.rename_input.read(cx).value().trim().to_string();
        let title = if text.is_empty() { None } else { Some(text) };
        let svc = self.svc.clone();
        let pending = self.pending_msg.clone();
        self.rt.spawn(async move {
            let m = match svc.rename_task(&id, title) {
                Ok(d) => match d.task.title {
                    Some(t) => format!("Задача переименована: «{t}» ({})", short_id(&id)),
                    None => format!("Название сброшено (по умолчанию): {}", short_id(&id)),
                },
                Err(e) => format!("Ошибка: {e}"),
            };
            pending.lock().unwrap().push(m);
        });
        self.rename_open = false;
        self.rename_target = None;
        cx.notify();
    }

    /// Открыть папку в файловом менеджере (Проводник / Finder).
    pub(crate) fn open_folder(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if !yd_core::fs_path(&path).exists() {
            self.push_log(format!("Папка ещё не создана: {}", path.display()));
            cx.notify();
            return;
        }
        #[cfg(windows)]
        let _ = std::process::Command::new("explorer.exe")
            .arg(&path)
            .spawn();
        #[cfg(target_os = "macos")]
        cx.open_with_system(&path);
        #[cfg(all(not(windows), not(target_os = "macos")))]
        let _ = std::process::Command::new("xdg-open").arg(&path).spawn();
        cx.notify();
    }

    /// Подставить путь из системного диалога в нужное поле.
    pub(crate) fn apply_browsed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = self.browsed.lock().unwrap().take();
        if let Some((kind, path)) = picked {
            let text = path.display().to_string();
            match kind {
                PickKind::SettingsDir => {
                    self.settings_dir_input
                        .update(cx, |st, cx| st.set_value(text, window, cx));
                }
                PickKind::TaskDest => {
                    self.dest_choice = Some(path);
                }
                PickKind::McpAllowedDir => {
                    self.mcp_path_input
                        .update(cx, |st, cx| st.set_value(text, window, cx));
                }
                PickKind::NotifySoundComplete => {
                    self.on_set_notify_sound_file(false, path, cx);
                }
                PickKind::NotifySoundError => {
                    self.on_set_notify_sound_file(true, path, cx);
                }
            }
        }
    }

    /// Открыть системный диалог выбора файла звука для уведомлений
    /// (асинхронно, чтобы не блокировать окно и корректно работать на главном
    /// потоке AppKit в macOS). `error` — звук ошибки, иначе звук завершения.
    pub(crate) fn pick_sound_file(&self, error: bool) {
        let slot = self.browsed.clone();
        self.rt.spawn(async move {
            let filter_name = if cfg!(target_os = "macos") {
                "Звук (WAV, MP3, OGG, FLAC, M4A, AAC, AIFF, CAF)"
            } else {
                "Звук (WAV, MP3, OGG, FLAC, M4A, AAC)"
            };
            if let Some(handle) = rfd::AsyncFileDialog::new()
                .add_filter(
                    filter_name,
                    yd_core::settings::supported_notify_sound_extensions(),
                )
                .pick_file()
                .await
            {
                let kind = if error {
                    PickKind::NotifySoundError
                } else {
                    PickKind::NotifySoundComplete
                };
                *slot.lock().unwrap() = Some((kind, handle.path().to_path_buf()));
            }
        });
    }

    /// Открыть системный диалог выбора папки (асинхронно, чтобы не блокировать
    /// окно и корректно работать на главном потоке AppKit в macOS).
    pub(crate) fn pick_folder(&self, kind: PickKind) {
        let slot = self.browsed.clone();
        self.rt.spawn(async move {
            if let Some(handle) = rfd::AsyncFileDialog::new().pick_folder().await {
                *slot.lock().unwrap() = Some((kind, handle.path().to_path_buf()));
            }
        });
    }

    /// Сообщить фоновому потоку снимков новый выбор и разбудить его.
    pub(crate) fn sync_selected_and_wake(&self) {
        *self
            .selected_shared
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = self.selected.clone();
        let _ = self.snap_tx.send(());
    }

    pub(crate) fn select(&mut self, id: String, cx: &mut Context<Self>) {
        self.selected = Some(id);
        self.detail = None;
        // Новая задача — снова показываем первое окно файлов.
        self.detail_window = DETAIL_WINDOW;
        *self.window_shared.lock().unwrap_or_else(|e| e.into_inner()) = DETAIL_WINDOW;
        self.sync_selected_and_wake();
        // Применить снимок выбранной задачи, не дожидаясь тика 250 мс.
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(30))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.refresh();
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Опубликовать выгруженную задачу (в фоне; ссылка попадёт в буфер и журнал).
    /// Отметить файлы скачивания «не скачивать» / вернуть в очередь.
    pub(crate) fn set_files_skipped(
        &mut self,
        id: String,
        indices: Vec<u32>,
        skipped: bool,
        cx: &mut Context<Self>,
    ) {
        if indices.is_empty() {
            return;
        }
        let svc = self.svc.clone();
        let pending = self.pending_msg.clone();
        // set_files_skipped читает/пишет redb — в blocking-пул, не в async-поток.
        self.rt.spawn_blocking(move || {
            if let Err(e) = svc.set_files_skipped(&id, &indices, skipped) {
                pending
                    .lock()
                    .unwrap()
                    .push(format!("Ошибка: не удалось изменить выбор файлов: {e}"));
            }
        });
        let _ = self.snap_tx.send(());
        cx.notify();
    }

    /// Показать больше файлов выбранной задачи: окно детали +400 (до 4000).
    pub(crate) fn more_files(&mut self, cx: &mut Context<Self>) {
        let n = (self.detail_window + DETAIL_WINDOW).min(DETAIL_WINDOW_MAX);
        self.detail_window = n;
        *self.window_shared.lock().unwrap_or_else(|e| e.into_inner()) = n;
        let _ = self.snap_tx.send(());
        cx.notify();
    }

    /// Кнопка «Все» в панели «Скачивать: …» — вернуть к скачиванию все
    /// пропущенные файлы задачи (индексы ищет движок, не окно детали).
    pub(crate) fn unskip_all(&mut self, id: String, cx: &mut Context<Self>) {
        let svc = self.svc.clone();
        let pending = self.pending_msg.clone();
        self.rt.spawn_blocking(move || {
            if let Err(e) = svc.unskip_all_files(&id) {
                pending
                    .lock()
                    .unwrap()
                    .push(format!("Ошибка: не удалось вернуть файлы: {e}"));
            }
        });
        let _ = self.snap_tx.send(());
        cx.notify();
    }

    pub(crate) fn request_publish(&mut self, id: String, cx: &mut Context<Self>) {
        let svc = self.svc.clone();
        let slot = self.publish_slot.clone();
        self.rt.spawn(async move {
            let res = svc
                .publish_task(&id)
                .await
                .map(|r| r.links)
                .map_err(|e| e.to_string());
            *slot.lock().unwrap() = Some((id, res));
        });
        self.push_log("Публикую на Диске…");
        cx.notify();
    }

    /// Закрыть публичный доступ к выгруженной задаче.
    pub(crate) fn request_unpublish(&mut self, id: String, cx: &mut Context<Self>) {
        let svc = self.svc.clone();
        let slot = self.unpublish_slot.clone();
        self.rt.spawn(async move {
            let res = svc.unpublish_task(&id).await.map_err(|e| e.to_string());
            *slot.lock().unwrap() = Some((id, res));
        });
        cx.notify();
    }

    /// Подхватить результаты публикации/снятия (вызывается тикером).
    pub(crate) fn apply_publish(&mut self, cx: &mut Context<Self>) {
        let pub_res = self.publish_slot.lock().unwrap().take();
        if let Some((id, res)) = pub_res {
            match res {
                Ok(links) => {
                    if let Some(first) = links.first() {
                        let text = if links.len() == 1 {
                            first.url.clone()
                        } else {
                            links
                                .iter()
                                .map(|l| l.url.clone())
                                .collect::<Vec<_>>()
                                .join("\n")
                        };
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        self.push_log(format!(
                            "Публичная ссылка скопирована в буфер: {}",
                            first.url
                        ));
                    }
                    self.public_links.insert(id, links);
                }
                Err(e) => self.push_log(format!("Ошибка: публикация не удалась: {e}")),
            }
        }
        let unp_res = self.unpublish_slot.lock().unwrap().take();
        if let Some((id, res)) = unp_res {
            match res {
                Ok(()) => {
                    self.public_links.remove(&id);
                    self.push_log("Публичный доступ закрыт");
                }
                Err(e) => self.push_log(format!("Ошибка: снять с публикации не удалось: {e}")),
            }
        }
    }

    /// Фоновая проверка подключения (страна/IP/провайдер).
    pub(crate) fn request_connection(&self) {
        let svc = self.svc.clone();
        let slot = self.conn.clone();
        *slot.lock().unwrap() = None;
        self.rt.spawn(async move {
            let res = svc.connection_info().await.map_err(|e| e.to_string());
            *slot.lock().unwrap() = Some(res);
        });
    }

    /// Фоновая загрузка данных аккаунта (при старте и после изменений).
    pub(crate) fn request_account(&self) {
        let svc = self.svc.clone();
        let slot = self.account_slot.clone();
        self.rt.spawn(async move {
            let res = match svc.account_info().await {
                Ok(info) => Ok(Some(info)),
                Err(e) if e.status() == Some(401) => Ok(None),
                Err(e) => Err(e.to_string()),
            };
            *slot.lock().unwrap() = Some(res);
        });
    }

    /// Выполнить асинхронное действие над сервисом; ошибку показать в баннере.
    pub(crate) fn act<F, Fut>(&self, ok_msg: String, make: F)
    where
        F: FnOnce(Arc<AppService>) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = Result<(), String>> + Send + 'static,
    {
        let svc = self.svc.clone();
        let pending = self.pending_msg.clone();
        self.rt.spawn(async move {
            match make(svc).await {
                Ok(()) => pending.lock().unwrap().push(ok_msg),
                Err(e) => pending.lock().unwrap().push(format!("Ошибка: {e}")),
            }
        });
        let _ = self.snap_tx.send(());
    }

    /// Поставить на паузу все активные и ожидающие задачи.
    pub(crate) fn pause_all_tasks(&mut self, cx: &mut Context<Self>) {
        let svc = self.svc.clone();
        let pending = self.pending_msg.clone();
        self.rt.spawn(async move {
            let m = match svc.pause_all_tasks() {
                Ok(r) if r.affected == 0 => "Пауза всех: активных и ожидающих задач нет.".into(),
                Ok(r) => format!("Пауза всех: поставлено на паузу задач — {}.", r.affected),
                Err(e) => format!("Ошибка: {e}"),
            };
            pending.lock().unwrap().push(m);
        });
        let _ = self.snap_tx.send(());
        cx.notify();
    }

    /// Продолжить все задачи на паузе (в очередь, старые первыми).
    pub(crate) fn resume_all_tasks(&mut self, cx: &mut Context<Self>) {
        let svc = self.svc.clone();
        let pending = self.pending_msg.clone();
        self.rt.spawn(async move {
            let m = match svc.resume_all_tasks().await {
                Ok(r) if r.affected == 0 => "Продолжить все: задач на паузе нет.".into(),
                Ok(r) => format!("Продолжить все: запущено задач — {}.", r.affected),
                Err(e) => format!("Ошибка: {e}"),
            };
            pending.lock().unwrap().push(m);
        });
        let _ = self.snap_tx.send(());
        cx.notify();
    }

    /// Свернуть/развернуть журнал и запомнить состояние (в настройках).
    pub(crate) fn toggle_log(&mut self, cx: &mut Context<Self>) {
        self.log_open = !self.log_open;
        let open = self.log_open;
        let svc = self.svc.clone();
        self.rt.spawn(async move {
            let _ = svc.update_settings(&SettingsPatch {
                log_open: Some(open),
                ..Default::default()
            });
        });
        cx.notify();
    }

    /// Поле «каждые N минут» в детали должно показывать интервал выбранной
    /// задачи; обновляем его только при смене выбранной задачи, чтобы не
    /// затирать ввод пользователя на каждом тике.
    pub(crate) fn sync_auto_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let sel = self.selected.clone();
        if sel == self.auto_min_task {
            return;
        }
        self.auto_min_task = sel.clone();
        let minutes = sel
            .as_deref()
            .and_then(|id| self.tasks.iter().find(|t| t.id == id))
            .map(|t| {
                t.auto_rescan_interval_minutes.clamp(
                    yd_core::AUTO_RESCAN_MIN_MINUTES,
                    yd_core::AUTO_RESCAN_MAX_MINUTES,
                )
            })
            .unwrap_or(yd_core::AUTO_RESCAN_DEFAULT_MINUTES);
        self.auto_min_input
            .update(cx, |st, cx| st.set_value(minutes.to_string(), window, cx));
    }

    pub(crate) fn set_theme(
        &mut self,
        theme: ThemePreference,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Theme::change сбрасывает цвета к встроенной теме — возвращаем палитру макета
        // (apply_theme_with_window выставляет активную тему и вызывает override_palette).
        apply_theme_with_window(cx, theme, Some(window));
        // Выбранная тема сохраняется в базе (state.db), чтобы пережить
        // перезапуск и обновление программы.
        let svc = self.svc.clone();
        let pending = self.pending_msg.clone();
        self.rt.spawn(async move {
            if let Err(e) = svc.update_settings(&SettingsPatch {
                theme: Some(theme),
                ..Default::default()
            }) {
                pending
                    .lock()
                    .unwrap()
                    .push(format!("Ошибка: не удалось сохранить тему: {e}"));
            }
        });
        cx.notify();
    }

    pub(crate) fn on_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let url = self.url_input.read(cx).value().trim().to_string();
        if url.is_empty() {
            self.push_log("Вставьте публичную ссылку (Яндекс.Диск или Облако Mail.ru).");
            cx.notify();
            return;
        }
        let dest_dir = self.dest_choice.clone();
        let verify = self.verify_setting;
        let svc = self.svc.clone();
        let pending = self.pending_msg.clone();
        self.rt.spawn(async move {
            let res = svc
                .create_download(CreateDownloadRequest {
                    url,
                    dest_dir,
                    concurrency: None,
                    verify: Some(verify),
                })
                .await;
            let m = match res {
                Ok(id) => {
                    // Название задачи приходит из метаданных ссылки чуть позже
                    // создания (prefetch в движке). Подождём немного, чтобы в
                    // журнале было имя, как в левой панели, а не только id.
                    let mut title: Option<String> = None;
                    for _ in 0..30 {
                        if let Ok(d) = svc.task_detail_page(&id, false, 0, 1)
                            && let Some(t) = d
                                .task
                                .title
                                .as_deref()
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                        {
                            title = Some(t.to_string());
                            break;
                        }
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    }
                    let label = match title {
                        Some(name) => format!("«{name}» ({})", short_id(&id)),
                        None => short_id(&id),
                    };
                    format!(
                        "Задача создана: {} (проверка хэшей {})",
                        label,
                        if verify { "вкл" } else { "выкл" }
                    )
                }
                Err(e) => format!("Ошибка: {e}"),
            };
            pending.lock().unwrap().push(m);
        });
        self.url_input
            .update(cx, |st, cx| st.set_value("", window, cx));
        cx.notify();
    }

    // ---------- Отрисовка ----------
}

impl Render for Root {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_auto_input(window, cx);
        let pal = palette(active_theme());
        let drop_entity = cx.entity();
        let mut root = div()
            .id("root")
            .relative()
            .size_full()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _: &MouseDownEvent, window, cx| {
                    // Клик по любому месту вне полей ввода снимает фокус
                    // (иначе подсветка и курсор остаются в поле после клика мимо).
                    window.blur(cx);
                }),
            )
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _w, cx| {
                if let Some((start_y, start_h)) = this.log_drag {
                    let dy = f32::from(ev.position.y) - start_y;
                    let h = (start_h - dy).clamp(80.0, 600.0);
                    if (h - this.log_height).abs() > 0.5 {
                        this.log_height = h;
                        cx.notify();
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _w, cx| {
                    if this.log_drag.take().is_some() {
                        this.save_log_height();
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _w, cx| {
                    if this.log_drag.take().is_some() {
                        this.save_log_height();
                        cx.notify();
                    }
                }),
            )
            .flex()
            .flex_col()
            .bg(pal.window)
            .text_color(pal.text)
            .text_sm()
            .child(self.render_header(cx));
        // Подвижный разделитель: ширина списка задач тянется мышью (240–680 px),
        // деталь занимает оставшееся место и подстраивается под ширину.
        root = root.child(
            div().flex_1().min_h_0().w_full().overflow_hidden().child(
                h_resizable("main-split")
                    .with_state(&self.resizable_state)
                    .on_resize({
                        let svc = self.svc.clone();
                        move |state, _window, cx| {
                            let w = state
                                .read(cx)
                                .sizes()
                                .first()
                                .map(|p| f32::from(*p).round() as u32)
                                .unwrap_or(0);
                            if (240..=680).contains(&w) {
                                let _ = svc.update_settings(&SettingsPatch {
                                    ui_left_panel_width: Some(w),
                                    ..Default::default()
                                });
                            }
                        }
                    })
                    .child(
                        resizable_panel()
                            .size(px(self.left_panel_width))
                            .size_range(px(240.)..px(680.))
                            .child(self.render_master(cx)),
                    )
                    .child(resizable_panel().child(self.render_detail(cx))),
            ),
        );
        root = root.child(self.render_log(cx));
        if self.settings_open {
            root = root.child(self.render_settings(cx));
        }
        if self.token_help_open {
            root = root.child(self.render_help_modal(cx));
        }
        if self.offline_help_open {
            root = root.child(self.render_offline_help(cx));
        }
        if self.google_help_open {
            root = root.child(self.render_google_help_modal(cx));
        }
        if self.confirm_delete.is_some() {
            root = root.child(self.render_confirm(cx));
        }
        if self.confirm_start_now.is_some() {
            root = root.child(self.render_start_now_confirm(cx));
        }
        if self.upload_open {
            root = root.child(self.render_upload(cx));
        }
        // Перетаскивание файлов/папок из проводника в окно: gpui отдаёт пути
        // в ExternalPaths, открываем окно выгрузки с уже добавленными путями.
        root = root.on_drop(
            move |paths: &ExternalPaths, _window: &mut Window, cx: &mut App| {
                let ps: Vec<PathBuf> = paths.paths().to_vec();
                if ps.is_empty() {
                    return;
                }
                drop_entity.update(cx, |this, cx| {
                    if !this.show_drop_zone {
                        return;
                    }
                    this.open_upload(Some(ps), cx);
                    this.push_log(
                        "Перетащено в окно — выберите папку на Диске и нажмите «Выгрузить»",
                    );
                    cx.notify();
                });
            },
        );
        root
    }
}

/// Иконка приложения для окна (PNG встроен в бинарь).
fn app_icon() -> Option<Arc<image::RgbaImage>> {
    let bytes = include_bytes!("../../../assets/icon.png");
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    Some(Arc::new(img))
}

/// Логотип в шапке окна: для светлых тем — «BLACK» (чёрная плитка),
/// для тёмных — «WHITE» (белая плитка). PNG встроены в бинарь.
pub(crate) fn icon_image() -> Arc<Image> {
    static LIGHT: std::sync::OnceLock<Arc<Image>> = std::sync::OnceLock::new();
    static DARK: std::sync::OnceLock<Arc<Image>> = std::sync::OnceLock::new();
    let dark = active_theme().is_dark();
    let slot = if dark { &DARK } else { &LIGHT };
    slot.get_or_init(|| {
        let bytes: &[u8] = if dark {
            include_bytes!("../../../assets/logo-white.png")
        } else {
            include_bytes!("../../../assets/logo-black.png")
        };
        Arc::new(Image::from_bytes(ImageFormat::Png, bytes.to_vec()))
    })
    .clone()
}

fn main() {
    let paths = AppPaths::resolve();
    startup::install_panic_hook(paths.logs_dir());

    // Один экземпляр на папку данных: второй не должен открывать state.db и
    // перезаписывать control.json работающего окна.
    let _instance = match startup::acquire_instance(&paths) {
        Ok(guard) => guard,
        Err(startup::InstanceError::AlreadyRunning) => {
            startup::already_running(&paths.logs_dir());
            return;
        }
        Err(startup::InstanceError::Os(e)) => {
            startup::fail_startup(
                &paths.logs_dir(),
                "Ошибка запуска Diskorust",
                &format!("Не удалось проверить, запущен ли Diskorust:\n{e}"),
            );
            return;
        }
    };

    // Журнал logs\diskorust.log: включаем после проверки единственного экземпляра,
    // чтобы второй процесс не писал в журнал работающего.
    let _log_guard = startup::init_logging(&paths.logs_dir());
    tracing::info!(version = env!("CARGO_PKG_VERSION"), "Diskorust запущен");

    let logs_dir = paths.logs_dir();
    let persist_token = std::env::var_os("DISKORUST_NO_KEYCHAIN")
        .map(|v| v.is_empty() || v == "0")
        .unwrap_or(true);
    let svc = match AppService::with_options(paths, None, persist_token) {
        Ok(s) => s,
        Err(e) => {
            let startup_log = logs_dir.join("startup.log");
            startup::fail_startup(
                &logs_dir,
                "Ошибка запуска Diskorust",
                &format!(
                    "Не удалось запустить сервис.\n\n{e}\n\nЧто делать: если Diskorust уже открыт — закройте его; проверьте права на папку данных и свободное место на диске. Подробности — в {}.",
                    startup_log.display()
                ),
            );
            return;
        }
    };

    // Токен-рантайм для сетевых действий движка (GPUI-поток его не блокирует).
    // Воркеров — по числу ядер (4..=8): на них идут до 16 параллельных
    // загрузок и потоковое хэширование; блокирующие записи redb вынесены в
    // blocking-пул (spawn_blocking), поэтому воркеры им не заняты.
    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(4, 8);
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(workers)
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            startup::fail_startup(
                &logs_dir,
                "Ошибка запуска Diskorust",
                &format!("Не удалось запустить фоновые потоки: {e}"),
            );
            return;
        }
    };
    let rt_handle = rt.handle().clone();

    // Контрольный loopback-API для MCP/CLI: поднимается в фоне и живёт, пока
    // запущено приложение. Ошибку не роняем — GUI работает и без него.
    let svc_ctrl = svc.clone();
    let ctrl: Arc<Mutex<Option<ControlServer>>> = Arc::new(Mutex::new(None));
    let ctrl_slot = ctrl.clone();
    let logs_dir_ctrl = logs_dir.clone();
    rt.spawn(async move {
        match svc_ctrl.start_control().await {
            Ok(server) => {
                *ctrl_slot.lock().unwrap() = Some(server);
            }
            Err(e) => {
                startup::log_startup(&logs_dir_ctrl, &format!("контрольный API не поднялся: {e}"));
                eprintln!("контрольный API не поднялся: {e}");
            }
        }
    });

    let initial_settings = svc.settings();
    let initial_theme = initial_settings.theme;
    let saved_window = initial_settings
        .ui_window_width
        .zip(initial_settings.ui_window_height);
    let ctrl_quit = ctrl.clone();
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            cx.on_app_quit(move |_cx| {
                crate::sound::stop_notification();
                if let Ok(mut guard) = ctrl_quit.lock() {
                    guard.take();
                }
                async {}
            })
            .detach();
            #[cfg(target_os = "macos")]
            {
                use gpui_kit::component::input::{Copy, Cut, Paste, Redo, SelectAll, Undo};
                cx.bind_keys([
                    KeyBinding::new("cmd-q", Quit, None),
                    KeyBinding::new("cmd-w", CloseWindow, None),
                ]);
                cx.on_action(|_: &Quit, cx| cx.quit());
                cx.on_action(|_: &CloseWindow, cx| {
                    if let Some(w) = cx.active_window() {
                        let _ = w.update(cx, |_, window, _| window.remove_window());
                    }
                });
                cx.on_window_closed(|cx, _| {
                    if cx.windows().is_empty() {
                        cx.quit();
                    }
                })
                .detach();
                cx.set_menus([
                    Menu::new("Diskorust").items([
                        MenuItem::os_submenu("Службы", SystemMenuType::Services),
                        MenuItem::separator(),
                        MenuItem::action("Завершить Diskorust", Quit),
                    ]),
                    Menu::new("Правка").items([
                        MenuItem::os_action("Отменить", Undo, OsAction::Undo),
                        MenuItem::os_action("Повторить", Redo, OsAction::Redo),
                        MenuItem::separator(),
                        MenuItem::os_action("Вырезать", Cut, OsAction::Cut),
                        MenuItem::os_action("Копировать", Copy, OsAction::Copy),
                        MenuItem::os_action("Вставить", Paste, OsAction::Paste),
                        MenuItem::os_action("Выбрать всё", SelectAll, OsAction::SelectAll),
                    ]),
                    Menu::new("Окно").items([MenuItem::action("Закрыть окно", CloseWindow)]),
                ]);
            }
            apply_theme(cx, initial_theme);
            let window_bounds = saved_window
                .map(|(w, h)| WindowBounds::centered(None, size(px(w as f32), px(h as f32)), cx));
            let options = WindowOptions {
                window_bounds,
                titlebar: Some(TitlebarOptions {
                    title: Some("Diskorust".into()),
                    ..Default::default()
                }),
                // Иконка окна/панели задач из assets/icon.png (в macOS .app иконку Dock задаёт Info.plist).
                icon: app_icon(),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(|cx| Root::new(svc.clone(), rt_handle.clone(), window, cx))
            })
            .detach_and_log_err(cx);
            #[cfg(target_os = "macos")]
            cx.activate(true);
        });
}
