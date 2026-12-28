//! `yd-app` — GUI на Rust + GPUI (`gpui-kit 1.1`): окно по утверждённому
//! макету C «мастер-деталь» (список задач слева, детали справа), светлая и
//! тёмная темы, выбор папки (поле + «Папкой по умолчанию»), проверка
//! подключения (страна/IP/провайдер — видно, идёт ли трафик через VPN).
//!
//! GUI владеет `AppService` (store + движок) и контрольным HTTP-API:
//! при старте поднимается loopback-сервер и пишется `control.json`, чтобы
//! `yadirust-mcp` и `yd` (CLI) могли подключаться к запущенному приложению.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::{Theme, ThemeMode, h_resizable, resizable_panel, ResizableState};
use gpui_kit::*;
use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use yd_api::{ConnectionInfo, DiskInfo};
use yd_core::{AppPaths, FileStatus, Task, TaskStatus};
use yd_service::{AppService, ControlServer, CreateDownloadRequest, SettingsPatch, TaskDetail};

// ---------- вспомогательные функции ----------

fn short_id(id: &str) -> String {
    id.chars().take(8).collect()
}

fn human_bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["Б", "КБ", "МБ", "ГБ", "ТБ"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{n} Б")
    } else {
        format!("{v:.1} {}", UNITS[i])
    }
}

fn account_login(info: &DiskInfo) -> String {
    info.user
        .as_ref()
        .and_then(|u| u.login.clone().or_else(|| u.display_name.clone()))
        .unwrap_or_else(|| "аккаунт".to_string())
}

fn task_status_text(s: TaskStatus) -> &'static str {
    match s {
        TaskStatus::Queued => "в очереди",
        TaskStatus::Scanning => "обход ссылки",
        TaskStatus::Running => "качается",
        TaskStatus::Paused => "пауза",
        TaskStatus::Verifying => "проверка",
        TaskStatus::Completed => "готово",
        TaskStatus::Failed => "ошибка",
        TaskStatus::Canceled => "отменена",
    }
}

fn task_status_color(s: TaskStatus) -> Hsla {
    match s {
        TaskStatus::Completed => rgb(0x37b26c).into(),
        TaskStatus::Failed => rgb(0xe5484d).into(),
        TaskStatus::Paused | TaskStatus::Canceled => rgb(0x8b93a5).into(),
        _ => rgb(0x5b7cfa).into(),
    }
}

fn file_status_text(s: FileStatus) -> &'static str {
    match s {
        FileStatus::Pending => "в очереди",
        FileStatus::Downloading => "качается",
        FileStatus::Verifying => "проверка",
        FileStatus::Done => "готово",
        FileStatus::Failed => "ошибка",
        FileStatus::Skipped => "пропущен",
        FileStatus::Paused => "пауза",
        FileStatus::Uploading => "выгрузка",
    }
}

fn file_status_color(s: FileStatus) -> Hsla {
    match s {
        FileStatus::Done => rgb(0x37b26c).into(),
        FileStatus::Failed => rgb(0xe5484d).into(),
        FileStatus::Paused => rgb(0x8b93a5).into(),
        _ => rgb(0x5b7cfa).into(),
    }
}

/// Какое поле заполнить путём, выбранным в системном диалоге «Выбор папки».
#[derive(Clone, Copy)]
enum PickKind {
    /// «Папка скачивания по умолчанию» в настройках.
    SettingsDir,
    /// «Папка назначения» текущей задачи в строке добавления.
    TaskDest,
}

// ---------- Экран (Root view) ----------

struct Root {
    svc: Arc<AppService>,
    rt: tokio::runtime::Handle,
    url_input: Entity<InputState>,
    /// Папка, выбранная для текущей загрузки через «Другая папка…» (None — по умолчанию).
    dest_choice: Option<PathBuf>,
    verify_flag: bool,
    tasks: Vec<Task>,
    selected: Option<String>,
    detail: Option<TaskDetail>,
    /// `None` — идёт проверка; `Some(Ok)` / `Some(Err)` — результат.
    conn: Arc<Mutex<Option<Result<ConnectionInfo, String>>>>,
    pending_msg: Arc<Mutex<Option<String>>>,
    msg: Option<String>,
    default_dir: PathBuf,
    /// Показывать ли IP в плашке «Подключение к ЯД» (ПКМ → «Показать IP»).
    show_ip: Rc<Cell<bool>>,
    /// Открыт ли оверлей «Настройки».
    settings_open: bool,
    /// Поле «Папка по умолчанию» в «Настройках».
    settings_dir_input: Entity<InputState>,
    /// Состояние подвижного разделителя между списком задач и деталью.
    resizable_state: Entity<ResizableState>,
    /// Результат выбора папки в системном диалоге (заполняется из фонового потока).
    browsed: Arc<Mutex<Option<(PickKind, PathBuf)>>>,
    /// Поле ввода OAuth-токена Яндекс.Диска в «Настройках».
    token_input: Entity<InputState>,
    /// Результат фонового запроса об аккаунте: Ok(Some) — подключён, Ok(None) — нет токена.
    account_slot: Arc<Mutex<Option<Result<Option<DiskInfo>, String>>>>,
    account_connected: bool,
    /// Токен сохранён (в памяти/диспетчере учётных данных Windows).
    account_token_present: bool,
    account_info: Option<DiskInfo>,
    account_err: Option<String>,
}

impl Root {
    fn new(
        svc: Arc<AppService>,
        rt: tokio::runtime::Handle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let settings = svc.settings();
        let default_dir = settings.default_download_dir();
        let verify_flag = settings.verify_after_download;

        let url_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Публичная ссылка: disk.yandex.ru/d/… или cloud.mail.ru/public/…")
        });
        let settings_dir_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Полный путь к папке, например D:\\Диск\\Загрузки")
        });
        let token_input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("OAuth-токен Яндекс.Диска (право «Доступ к Диску»)")
        });
        let resizable_state = cx.new(|_| ResizableState::default());

        let mut root = Self {
            svc,
            rt,
            url_input,
            dest_choice: None,
            verify_flag,
            tasks: Vec::new(),
            selected: None,
            detail: None,
            conn: Arc::new(Mutex::new(None)),
            pending_msg: Arc::new(Mutex::new(None)),
            msg: None,
            default_dir,
            show_ip: Rc::new(Cell::new(false)),
            settings_open: false,
            settings_dir_input,
            resizable_state,
            browsed: Arc::new(Mutex::new(None)),
            token_input,
            account_slot: Arc::new(Mutex::new(None)),
            account_connected: false,
            account_token_present: false,
            account_info: None,
            account_err: None,
        };
        root.refresh();
        root.request_connection();
        root.request_account();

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

    fn refresh(&mut self) {
        if let Ok(tasks) = self.svc.list_tasks() {
            self.tasks = tasks;
        }
        if let Some(m) = self.pending_msg.lock().unwrap().take() {
            self.msg = Some(m);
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
        self.default_dir = self.svc.settings().default_download_dir();
        if self.selected.is_none() {
            if let Some(t) = self.tasks.first() {
                self.selected = Some(t.id.clone());
            }
        }
        if let Some(id) = self.selected.clone() {
            self.detail = self.svc.task_detail(&id, false).ok();
            if self.detail.is_none() && !self.tasks.iter().any(|t| t.id == id) {
                self.selected = None;
            }
        }
    }

    /// Подставить путь из системного диалога в нужное поле.
    fn apply_browsed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
            }
        }
    }

    /// Открыть системный диалог выбора папки (в отдельном потоке, чтобы не
    /// блокировать окно). Результат подхватит тикер и заполнит поле.
    fn pick_folder(&self, kind: PickKind) {
        let slot = self.browsed.clone();
        std::thread::spawn(move || {
            if let Some(path) = rfd::FileDialog::new().pick_folder() {
                *slot.lock().unwrap() = Some((kind, path));
            }
        });
    }

    fn select(&mut self, id: String, cx: &mut Context<Self>) {
        self.selected = Some(id);
        if let Some(id) = self.selected.clone() {
            self.detail = self.svc.task_detail(&id, false).ok();
        }
        cx.notify();
    }

    /// Фоновая проверка подключения (страна/IP/провайдер).
    fn request_connection(&self) {
        let svc = self.svc.clone();
        let slot = self.conn.clone();
        *slot.lock().unwrap() = None;
        self.rt.spawn(async move {
            let res = svc.connection_info().await.map_err(|e| e.to_string());
            *slot.lock().unwrap() = Some(res);
        });
    }

    /// Фоновая загрузка данных аккаунта (при старте и после изменений).
    fn request_account(&self) {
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

    fn on_save_token(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let token = self.token_input.read(cx).value().trim().to_string();
        if token.is_empty() {
            self.msg = Some("Вставьте OAuth-токен Яндекс.Диска.".into());
            cx.notify();
            return;
        }
        let svc = self.svc.clone();
        let pending = self.pending_msg.clone();
        let account_slot = self.account_slot.clone();
        self.rt.spawn(async move {
            match svc.set_token(&token).await {
                Ok(info) => {
                    *pending.lock().unwrap() = Some(format!("Аккаунт подключён: {}", account_login(&info)));
                    *account_slot.lock().unwrap() = Some(Ok(Some(info)));
                }
                Err(e) => {
                    *pending.lock().unwrap() = Some(format!("Токен не принят: {e}"));
                }
            }
        });
        self.token_input.update(cx, |st, cx| st.set_value("", window, cx));
        cx.notify();
    }

    fn on_logout(&mut self, _: &ClickEvent, _window: &mut Window, cx: &mut Context<Self>) {
        self.svc.logout();
        self.account_connected = false;
        self.account_info = None;
        self.account_err = None;
        self.account_token_present = false;
        self.msg = Some("Аккаунт отключён, токен удалён из Windows.".into());
        cx.notify();
    }

    /// Выполнить асинхронное действие над сервисом; ошибку показать в баннере.
    fn act<F, Fut>(&self, make: F)
    where
        F: FnOnce(Arc<AppService>) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = Result<(), String>> + Send + 'static,
    {
        let svc = self.svc.clone();
        let pending = self.pending_msg.clone();
        self.rt.spawn(async move {
            if let Err(e) = make(svc).await {
                *pending.lock().unwrap() = Some(format!("Ошибка: {e}"));
            }
        });
    }

    fn set_theme(&mut self, mode: ThemeMode, window: &mut Window, cx: &mut Context<Self>) {
        Theme::change(mode, Some(window), cx);
        cx.notify();
    }

    fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_open = true;
        let path = self.default_dir.display().to_string();
        self.settings_dir_input
            .update(cx, |st, cx| st.set_value(path, window, cx));
        cx.notify();
    }

    fn close_settings(&mut self, cx: &mut Context<Self>) {
        self.settings_open = false;
        cx.notify();
    }

    fn on_add(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let url = self.url_input.read(cx).value().trim().to_string();
        if url.is_empty() {
            self.msg = Some("Вставьте публичную ссылку (Яндекс.Диск или Облако Mail.ru).".into());
            cx.notify();
            return;
        }
        let dest_dir = self.dest_choice.clone();
        let verify = self.verify_flag;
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
                Ok(id) => format!("Задача создана: {}", short_id(&id)),
                Err(e) => format!("Ошибка: {e}"),
            };
            *pending.lock().unwrap() = Some(m);
        });
        self.msg = None;
        self.url_input
            .update(cx, |st, cx| st.set_value("", window, cx));
        cx.notify();
    }

    fn on_save_default_dir(&mut self, _: &ClickEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let dest = self.settings_dir_input.read(cx).value().trim().to_string();
        if dest.is_empty() {
            self.msg = Some("Впишите путь к папке скачивания по умолчанию.".into());
            cx.notify();
            return;
        }
        let path = PathBuf::from(dest);
        let svc = self.svc.clone();
        let pending = self.pending_msg.clone();
        self.rt.spawn(async move {
            let res = svc.update_settings(&SettingsPatch {
                default_dest_dir: Some(path),
                ..Default::default()
            });
            let m = match res {
                Ok(r) => format!("Папка по умолчанию теперь: {}", r.default_dest_dir.display()),
                Err(e) => format!("Ошибка: {e}"),
            };
            *pending.lock().unwrap() = Some(m);
        });
        cx.notify();
    }

    // ---------- Отрисовка ----------

    fn render_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = Theme::global(cx).colors;
        let conn_text = match self.conn.lock().unwrap().as_ref() {
            None => "Подключение к ЯД: проверка…".to_string(),
            Some(Ok(c)) => {
                let mut t = c.summary_ru();
                if self.show_ip.get() {
                    t.push_str(&format!(" · IP {}", c.ip));
                }
                t
            }
            Some(Err(_)) => "Подключение к ЯД: не удалось определить".to_string(),
        };
        let show_ip_cell = self.show_ip.clone();
        let show_ip_label = if self.show_ip.get() {
            "Скрыть IP"
        } else {
            "Показать IP"
        };
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap_3()
            .px_4()
            .h(px(56.))
            .bg(colors.title_bar)
            .border_b_1()
            .border_color(colors.border)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::BOLD)
                            .child("Yadirust"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(colors.muted_foreground)
                            .child("публичные ссылки: Яндекс.Диск и Облако Mail.ru"),
                    ),
            )
            .child(div().flex_1())
            .child(
                div()
                    .id("conn")
                    .cursor_pointer()
                    .text_xs()
                    .text_color(colors.muted_foreground)
                    .max_w(px(640.))
                    .truncate()
                    .child(conn_text)
                    .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                        this.request_connection();
                        cx.notify();
                    }))
                    .context_menu(move |menu, _, _| {
                        let cell = show_ip_cell.clone();
                        menu.item(
                            PopupMenuItem::new(show_ip_label).on_click(move |_, _, _| {
                                cell.set(!cell.get());
                            }),
                        )
                    }),
            )
            .child(
                Button::new("settings")
                    .label("Настройки")
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.open_settings(window, cx)
                    })),
            )
            .into_any_element()
    }

    fn render_add_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = Theme::global(cx).colors;
        let mut row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .child(div().flex_1().min_w_0().child(Input::new(&self.url_input)))
            .child(
                Button::new("dest-browse")
                    .label("Выбрать папку…")
                    .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                        this.pick_folder(PickKind::TaskDest);
                        cx.notify();
                    })),
            );
        if let Some(d) = &self.dest_choice {
            row = row.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .max_w(px(280.))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .text_color(colors.muted_foreground)
                            .child(format!("→ {}", d.display())),
                    )
                    .child(
                        Button::new("dest-reset")
                            .ghost()
                            .label("×")
                            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                this.dest_choice = None;
                                cx.notify();
                            })),
                    ),
            );
        }
        row = row
            .child(
                Checkbox::new("verify")
                    .checked(self.verify_flag)
                    .label("Проверять хэш")
                    .on_click(cx.listener(|this, checked: &bool, _w, cx| {
                        this.verify_flag = *checked;
                        cx.notify();
                    })),
            )
            .child(
                Button::new("add")
                    .primary()
                    .label("Скачать")
                    .on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
                        this.on_add(ev, window, cx)
                    })),
            );
        div()
            .flex()
            .flex_col()
            .gap_1()
            .px_4()
            .py_3()
            .border_b_1()
            .border_color(colors.border)
            .child(row)
            .child(
                div()
                    .text_xs()
                    .text_color(colors.muted_foreground)
                    .child(format!(
                        "Куда скачивать: по умолчанию — {} (сменить — в «Настройках»). \
                         Кнопка «Выбрать папку…» — скачать эту загрузку в другую папку (не по умолчанию).",
                        self.default_dir.display()
                    )),
            )
            .into_any_element()
    }

    fn render_banner(&self, text: String, cx: &mut Context<Self>) -> AnyElement {
        let colors = Theme::global(cx).colors;
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap_3()
            .px_4()
            .py_2()
            .bg(colors.secondary)
            .child(div().flex_1().text_sm().child(text))
            .child(
                Button::new("banner-close")
                    .ghost()
                    .label("Скрыть")
                    .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                        this.msg = None;
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    fn render_master(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = Theme::global(cx).colors;
        let mut list = div()
            .id("task-list")
            .flex()
            .flex_col()
            .gap_1()
            .overflow_y_scroll();
        if self.tasks.is_empty() {
            list = list.child(
                div()
                    .p_4()
                    .text_color(colors.muted_foreground)
                    .child("Задач пока нет. Вставьте ссылку выше и нажмите «Скачать»."),
            );
        }
        for (i, t) in self.tasks.iter().enumerate() {
            let id = t.id.clone();
            let selected = self.selected.as_deref() == Some(t.id.as_str());
            let pct = (t.progress_fraction() * 100.0) as f32;
            let status = t.status;
            let row_bg = if selected {
                colors.secondary
            } else {
                colors.background
            };
            let click = cx.listener(move |this, _: &ClickEvent, _w, cx| this.select(id.clone(), cx));
            list = list.child(
                div()
                    .id(SharedString::from(format!("task-row-{i}")))
                    .cursor_pointer()
                    .p_3()
                    .rounded(px(8.))
                    .bg(row_bg)
                    .flex()
                    .flex_col()
                    .gap_1()
                    .on_click(click)
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .whitespace_nowrap()
                                    .text_color(task_status_color(status))
                                    .child(task_status_text(status)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .child(t.dest_dir.display().to_string()),
                            ),
                    )
                    .child(Progress::new(SharedString::from(format!("p-{i}"))).value(pct))
                    .child(
                        div()
                            .text_xs()
                            .text_color(colors.muted_foreground)
                            .child(format!(
                                "{} / {} · {} / {} · {}%",
                                t.done_files,
                                t.total_files,
                                human_bytes(t.done_bytes),
                                human_bytes(t.total_bytes),
                                pct as i32
                            )),
                    ),
            );
        }
        div()
            .w_full()
            .h_full()
            .min_w_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                div()
                    .px_4()
                    .pt_3()
                    .pb_2()
                    .text_xs()
                    .text_color(colors.muted_foreground)
                    .child(format!("ЗАДАЧИ · {}", self.tasks.len())),
            )
            .child(div().flex_1().min_h_0().px_2().child(list))
            .into_any_element()
    }

    fn render_actions(&self, status: TaskStatus, id: &str, cx: &mut Context<Self>) -> AnyElement {
        let active = matches!(
            status,
            TaskStatus::Queued | TaskStatus::Scanning | TaskStatus::Running | TaskStatus::Verifying
        );
        let can_verify = !active;
        let mut row = div().flex().flex_row().items_center().gap_2();

        if active {
            let id = id.to_string();
            row = row.child(
                Button::new("act-pause")
                    .label("Пауза")
                    .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                        let id = id.clone();
                        this.act(move |svc| async move {
                            svc.pause(&id).await.map_err(|e| e.to_string())
                        });
                        cx.notify();
                    })),
            );
        }
        if status == TaskStatus::Paused {
            let id = id.to_string();
            row = row.child(
                Button::new("act-resume")
                    .primary()
                    .label("Продолжить")
                    .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                        let id = id.clone();
                        this.act(move |svc| async move {
                            svc.resume(&id).await.map_err(|e| e.to_string())
                        });
                        cx.notify();
                    })),
            );
        }
        if active || status == TaskStatus::Paused {
            let id = id.to_string();
            row = row.child(
                Button::new("act-cancel")
                    .label("Отменить")
                    .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                        let id = id.clone();
                        this.act(move |svc| async move {
                            svc.cancel(&id).await.map_err(|e| e.to_string())
                        });
                        cx.notify();
                    })),
            );
        }
        if can_verify {
            let id = id.to_string();
            row = row.child(
                Button::new("act-verify")
                    .label("Проверить хэши")
                    .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                        let id = id.clone();
                        this.act(move |svc| async move {
                            svc.verify(&id).await.map_err(|e| e.to_string())
                        });
                        cx.notify();
                    })),
            );
        }
        let id = id.to_string();
        row = row.child(
            Button::new("act-remove")
                .danger()
                .label("Удалить")
                .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                    let id = id.clone();
                    this.act(move |svc| async move {
                        svc.remove(&id).await.map_err(|e| e.to_string())
                    });
                    cx.notify();
                })),
        );
        row.into_any_element()
    }

    fn render_detail(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = Theme::global(cx).colors;
        let Some(detail) = &self.detail else {
            return div()
                .w_full()
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .text_color(colors.muted_foreground)
                        .child("Выберите задачу слева или добавьте новую ссылку."),
                )
                .into_any_element();
        };
        let t = &detail.task;
        let pct = (t.progress_fraction() * 100.0) as f32;
        let status = t.status;

        let mut col = div()
            .w_full()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_4()
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::BOLD)
                            .child(format!("Задача {}", short_id(&t.id))),
                    )
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(task_status_color(status))
                            .child(task_status_text(status)),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(colors.muted_foreground)
                    .truncate()
                    .child(format!("Папка: {}", t.dest_dir.display())),
            )
            .child(Progress::new("detail-progress").value(pct))
            .child(
                div()
                    .text_sm()
                    .text_color(colors.muted_foreground)
                    .child(format!(
                        "Файлов: {} из {} · {} из {} · {}%",
                        t.done_files,
                        t.total_files,
                        human_bytes(t.done_bytes),
                        human_bytes(t.total_bytes),
                        pct as i32
                    )),
            );
        if let Some(e) = &t.error {
            col = col.child(div().text_sm().text_color(rgb(0xe5484d)).child(e.clone()));
        }
        col = col.child(self.render_actions(status, &t.id, cx));

        let mut files_el = div()
            .id("files")
            .flex()
            .flex_col()
            .gap_1()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        if detail.files.is_empty() {
            files_el = files_el.child(
                div()
                    .text_color(colors.muted_foreground)
                    .child("Список файлов ещё не получен (идёт обход ссылки)."),
            );
        }
        let shown = detail.files.len().min(400);
        for f in detail.files.iter().take(shown) {
            files_el = files_el.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .py_1()
                    .child(
                        div()
                            .w(px(96.))
                            .whitespace_nowrap()
                            .text_xs()
                            .text_color(file_status_color(f.status))
                            .child(file_status_text(f.status)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(f.local_rel.display().to_string()),
                    )
                    .child(
                        div()
                            .whitespace_nowrap()
                            .text_xs()
                            .text_color(colors.muted_foreground)
                            .child(format!(
                                "{} / {}",
                                human_bytes(f.bytes_done),
                                human_bytes(f.size)
                            )),
                    ),
            );
            if let Some(e) = &f.error {
                files_el = files_el.child(
                    div()
                        .pl(px(104.))
                        .text_xs()
                        .text_color(rgb(0xe5484d))
                        .child(e.clone()),
                );
            }
        }
        if detail.files.len() > shown {
            files_el = files_el.child(
                div()
                    .pt_2()
                    .text_xs()
                    .text_color(colors.muted_foreground)
                    .child(format!(
                        "…и ещё {} файлов (показаны первые {shown})",
                        detail.files.len() - shown
                    )),
            );
        }
        col.child(
            div()
                .text_xs()
                .text_color(colors.muted_foreground)
                .child(format!("ФАЙЛЫ · {}", detail.files.len())),
        )
        .child(files_el)
        .into_any_element()
    }

    fn render_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = Theme::global(cx).colors;
        let dark = Theme::global(cx).mode.is_dark();
        // Секция «Аккаунт Яндекс.Диска».
        let account_section = if self.account_connected {
            let login = self
                .account_info
                .as_ref()
                .map(account_login)
                .unwrap_or_else(|| "аккаунт".into());
            let usage = self
                .account_info
                .as_ref()
                .map(|i| {
                    format!(
                        "занято {} из {}",
                        human_bytes(i.used_space),
                        human_bytes(i.total_space)
                    )
                })
                .unwrap_or_default();
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .text_color(colors.muted_foreground)
                        .child("Аккаунт Яндекс.Диска"),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(format!("{login} · {usage}")),
                        )
                        .child(
                            Button::new("account-logout")
                                .label("Выйти")
                                .on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
                                    this.on_logout(ev, window, cx)
                                })),
                        ),
                )
        } else {
            let mut col = div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .text_color(colors.muted_foreground)
                        .child("Аккаунт Яндекс.Диска"),
                );
            if let Some(e) = &self.account_err {
                col = col.child(div().text_xs().text_color(rgb(0xe5484d)).child(e.clone()));
            }
            col = col.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(Input::new(&self.token_input)))
                    .child(
                        Button::new("account-save")
                            .primary()
                            .label("Сохранить токен")
                            .on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
                                this.on_save_token(ev, window, cx)
                            })),
                    ),
            );
            if self.account_token_present {
                col = col.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_xs()
                                .text_color(rgb(0xd99a1c))
                                .child("В Windows сохранён токен, но аккаунт сейчас не подключён."),
                        )
                        .child(
                            Button::new("account-delete-token")
                                .label("Удалить токен из Windows")
                                .on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
                                    this.on_logout(ev, window, cx)
                                })),
                        ),
                );
            }
            col.child(
                div()
                    .text_xs()
                    .text_color(colors.muted_foreground)
                    .child("Не подключено. Нужен OAuth-токен с правом «Доступ к Диску» (oauth.yandex.ru); хранится в диспетчере учётных данных Windows."),
            )
        };
        div()
            .id("settings-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .h_full()
            .bg(hsla(0., 0., 0., 0.45))
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| this.close_settings(cx)))
            .child(
                div()
                    .id("settings-panel")
                    .on_click(cx.listener(|_, _: &ClickEvent, _w, cx| cx.stop_propagation()))
                    .w(px(560.))
                    .max_w(relative(0.9))
                    .bg(colors.background)
                    .text_color(colors.foreground)
                    .rounded(px(12.))
                    .border_1()
                    .border_color(colors.border)
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .child(div().text_lg().font_weight(FontWeight::BOLD).child("Настройки"))
                            .child(div().flex_1())
                            .child(
                                Button::new("settings-close")
                                    .ghost()
                                    .label("Закрыть")
                                    .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                        this.close_settings(cx)
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(colors.muted_foreground)
                                    .child("Тема оформления"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        Button::new("theme-light")
                                            .label("Светлая")
                                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                                this.set_theme(ThemeMode::Light, window, cx)
                                            })),
                                    )
                                    .child(
                                        Button::new("theme-dark")
                                            .label("Тёмная")
                                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                                this.set_theme(ThemeMode::Dark, window, cx)
                                            })),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(colors.muted_foreground)
                                            .child(format!(
                                                "сейчас: {}",
                                                if dark { "тёмная" } else { "светлая" }
                                            )),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(colors.muted_foreground)
                                    .child("Папка скачивания по умолчанию"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .child(Input::new(&self.settings_dir_input)),
                                    )
                                    .child(
                                        Button::new("settings-browse")
                                            .label("Обзор…")
                                            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                                this.pick_folder(PickKind::SettingsDir);
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("settings-save-dir")
                                            .primary()
                                            .label("Сохранить")
                                            .on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
                                                this.on_save_default_dir(ev, window, cx)
                                            })),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(colors.muted_foreground)
                                    .child(format!("Сейчас: {}", self.default_dir.display())),
                            ),
                    )
                    .child(account_section),
            )
            .into_any_element()
    }
}

impl Render for Root {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = Theme::global(cx).colors;
        let mut root = div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(colors.background)
            .text_color(colors.foreground)
            .text_sm()
            .child(self.render_header(cx))
            .child(self.render_add_bar(cx));
        if let Some(m) = self.msg.clone() {
            root = root.child(self.render_banner(m, cx));
        }
        // Подвижный разделитель: ширина списка задач тянется мышью (240–680 px),
        // деталь занимает оставшееся место и подстраивается под ширину.
        root = root.child(
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_hidden()
                .child(
                    h_resizable("main-split")
                        .with_state(&self.resizable_state)
                        .child(
                            resizable_panel()
                                .size(px(360.))
                                .size_range(px(240.)..px(680.))
                                .child(self.render_master(cx)),
                        )
                        .child(resizable_panel().child(self.render_detail(cx))),
                ),
        );
        if self.settings_open {
            root = root.child(self.render_settings(cx));
        }
        root
    }
}

fn main() {
    let paths = AppPaths::resolve();
    let svc = match AppService::new(paths) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("Yadirust: не удалось запустить сервис: {e}");
            return;
        }
    };

    // Токен-рантайм для сетевых действий движка (GPUI-поток его не блокирует).
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("tokio runtime");
    let rt_handle = rt.handle().clone();

    // Контрольный loopback-API для MCP/CLI: поднимается в фоне и живёт, пока
    // запущено приложение. Ошибку не роняем — GUI работает и без него.
    let svc_ctrl = svc.clone();
    let ctrl: Arc<Mutex<Option<ControlServer>>> = Arc::new(Mutex::new(None));
    let ctrl_slot = ctrl.clone();
    rt.spawn(async move {
        match svc_ctrl.start_control().await {
            Ok(server) => {
                *ctrl_slot.lock().unwrap() = Some(server);
            }
            Err(e) => {
                eprintln!("контрольный API не поднялся: {e}");
            }
        }
    });

    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            let options = WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some("Yadirust".into()),
                    ..Default::default()
                }),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(|cx| Root::new(svc.clone(), rt_handle.clone(), window, cx))
            })
            .detach_and_log_err(cx);
        });
}
