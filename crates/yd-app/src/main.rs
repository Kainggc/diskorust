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
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::{Theme, ThemeMode, h_resizable, resizable_panel, ResizableState};
use gpui_kit::*;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use yd_api::{ConnectionInfo, DiskInfo};
use yd_core::{AppPaths, ByteFormat, FileStatus, Task, TaskKind, TaskStatus};
use yd_service::{
    AppService, ControlServer, CreateDownloadRequest, CreateUploadRequest, DeviceState, PublicLink,
    SettingsPatch, TaskDetail, UpdateStatus,
};

// ---------- вспомогательные функции ----------

/// Обрезает начало строки, оставляя конец: «D:\\Очень\\длинный\\путь\\Папка» → «…длинный\\путь\\Папка».
/// Текущее время в миллисекундах Unix.
fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn ellipsize_start(s: &str, max_chars: usize) -> String {
    let n = s.chars().count();
    if n <= max_chars {
        s.to_string()
    } else {
        let tail: String = s.chars().skip(n - max_chars + 1).collect();
        format!("…{tail}")
    }
}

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

fn task_status_text(s: TaskStatus, upload: bool) -> &'static str {
    match s {
        TaskStatus::Queued => "в очереди",
        TaskStatus::Scanning => if upload { "обход папок" } else { "обход ссылки" },
        TaskStatus::Running => if upload { "выгружается" } else { "качается" },
        TaskStatus::Paused => "пауза",
        TaskStatus::Verifying => "проверка",
        TaskStatus::Completed => "готово",
        TaskStatus::Failed => "ошибка",
        TaskStatus::Canceled => "отменена",
    }
}

/// Цвета интерфейса из утверждённого макета C: светлая — Fluent-серый +
/// индиго (#5b5ce6), тёмная — цвета варианта B (#141518 / #ffdb4d / #37b26c).
#[derive(Clone, Copy)]
struct Pal {
    window: Hsla,
    panel: Hsla,
    detail: Hsla,
    border: Hsla,
    border_soft: Hsla,
    text: Hsla,
    muted: Hsla,
    card: Hsla,
    card_border: Hsla,
    accent: Hsla,
    accent_fg: Hsla,
    ok: Hsla,
    err: Hsla,
    warn: Hsla,
    run: Hsla,
    /// Фон окна для `colors.background` в тёмной теме (в светлой фон полей
    /// белый: gpui-component красит поле ввода в `colors.background`).
    field_bg_light: Hsla,
    /// `colors.input`: рамка полей ввода и обычных кнопок (в тёмной теме из
    /// него же делается фон поля с прозрачностью 0.7).
    field_border: Hsla,
    /// Обычная кнопка (Default): фон / наведение / нажатие.
    button_bg: Hsla,
    button_hover: Hsla,
    button_active: Hsla,
    /// Кнопка danger (мягкая красная).
    danger_bg: Hsla,
    danger_hover: Hsla,
    danger_active: Hsla,
    danger_fg: Hsla,
}

fn hx(v: u32) -> Hsla {
    rgb(v).into()
}

fn palette(dark: bool) -> Pal {
    if dark {
        Pal {
            window: hx(0x141518),
            panel: hx(0x181a1e),
            detail: hx(0x141518),
            border: hx(0x26282e),
            border_soft: hx(0x23262c),
            text: hx(0xe6e7ea),
            muted: hx(0x868c98),
            card: hx(0x1b1d22),
            card_border: hx(0x282b32),
            accent: hx(0xffdb4d),
            accent_fg: hx(0x16171a),
            ok: hx(0x37b26c),
            err: hx(0xe5484d),
            warn: hx(0xe0b23c),
            run: hx(0xffdb4d),
            field_bg_light: hx(0x141518),
            field_border: hx(0x3a4150),
            button_bg: hx(0x262b34),
            button_hover: hx(0x2f3542),
            button_active: hx(0x3a4150),
            danger_bg: hx(0x3a2224),
            danger_hover: hx(0x472a2d),
            danger_active: hx(0x543135),
            danger_fg: hx(0xff8a80),
        }
    } else {
        Pal {
            window: hx(0xeef0f5),
            panel: hx(0xf7f8fb),
            detail: hx(0xffffff),
            border: hx(0xe1e5ec),
            border_soft: hx(0xeef0f5),
            text: hx(0x1a1c20),
            muted: hx(0x737987),
            card: hx(0xf7f8fb),
            card_border: hx(0xe6e9f0),
            accent: hx(0x5b5ce6),
            accent_fg: hx(0xffffff),
            ok: hx(0x1a9b54),
            err: hx(0xd6453a),
            warn: hx(0xc79a2b),
            run: hx(0x5b5ce6),
            field_bg_light: hx(0xffffff),
            field_border: hx(0xc3c9d6),
            button_bg: hx(0xffffff),
            button_hover: hx(0xf1f3f8),
            button_active: hx(0xe8ebf2),
            danger_bg: hx(0xfdeceb),
            danger_hover: hx(0xfbe0de),
            danger_active: hx(0xf8d3d0),
            danger_fg: hx(0xb93a30),
        }
    }
}

/// Перенести палитру макета в глобальную тему gpui-component (кнопки, поля,
/// чекбоксы, прогресс наследуют акцент и цвета из `Pal`).
fn override_palette(cx: &mut App, dark: bool) {
    let p = palette(dark);
    let t = Theme::global_mut(cx);
    let c = &mut t.colors;
    // В светлой теме gpui-component красит поля ввода в colors.background —
    // поэтому там белый (поле выделяется на сером окне), в тёмной — фон окна.
    c.background = if dark { p.window } else { p.field_bg_light };
    c.foreground = p.text;
    c.border = p.border;
    c.muted = p.card;
    c.muted_foreground = p.muted;
    c.secondary = p.card;
    c.secondary_foreground = p.text;
    c.primary = p.accent;
    c.primary_foreground = p.accent_fg;
    c.primary_hover = p.accent;
    c.primary_active = p.accent;
    c.ring = p.accent;
    c.input = p.field_border;
    c.title_bar = p.panel;
    c.sidebar = p.panel;
    c.sidebar_border = p.border;
    c.progress_bar = p.accent;
    c.danger = p.err;
    c.button = p.button_bg;
    c.button_hover = p.button_hover;
    c.button_active = p.button_active;
    c.button_foreground = p.text;
    c.button_primary = p.accent;
    c.button_primary_hover = p.accent;
    c.button_primary_active = p.accent;
    c.button_primary_foreground = p.accent_fg;
    c.button_danger = p.danger_bg;
    c.button_danger_hover = p.danger_hover;
    c.button_danger_active = p.danger_active;
    c.button_danger_foreground = p.danger_fg;
    c.list_hover = p.card;
    c.list_even = p.panel;
}

fn apply_theme(cx: &mut App, dark: bool) {
    Theme::change(
        if dark { ThemeMode::Dark } else { ThemeMode::Light },
        None,
        cx,
    );
    override_palette(cx, dark);
}

fn task_status_color(s: TaskStatus, p: Pal) -> Hsla {
    match s {
        TaskStatus::Completed => p.ok,
        TaskStatus::Failed => p.err,
        TaskStatus::Paused | TaskStatus::Canceled => p.warn,
        _ => p.run,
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

fn file_status_color(s: FileStatus, p: Pal) -> Hsla {
    match s {
        FileStatus::Done => p.ok,
        FileStatus::Failed => p.err,
        FileStatus::Paused | FileStatus::Pending | FileStatus::Skipped => p.muted,
        _ => p.run,
    }
}

/// Короткая подпись источника задачи: ссылка без схемы.
fn source_short(url: &str) -> String {
    let s = url.trim();
    let s = s
        .strip_prefix("https://")
        .or_else(|| s.strip_prefix("http://"))
        .unwrap_or(s);
    s.trim_end_matches('/').to_string()
}

/// Отображаемое название задачи: переименованное или из публичной ссылки,
/// иначе «Задача 654a35b0».
fn task_title(t: &Task) -> String {
    match t.title.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(name) => name.to_string(),
        None => format!("Задача {}", short_id(&t.id)),
    }
}

fn task_url(t: &Task) -> String {
    match &t.source {
        yd_core::TaskSource::PublicLink { url, .. } => url.clone(),
        _ => String::new(),
    }
}

/// Родительская папка пути на Диске (`/backups/2026` → `/backups`, `/x` → `/`).
fn parent_dir(path: &str) -> String {
    match path.rfind('/') {
        Some(0) | None => "/".to_string(),
        Some(i) => path[..i].to_string(),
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

/// Сглаженная скорость выбранной задачи (байт/с): считается в GUI по
/// приращению `done_bytes` между тиками обновления.
struct SpeedCalc {
    task_id: String,
    last_bytes: u64,
    at: Instant,
    bps: f64,
}

/// Сглаженная скорость отдельного файла (байт/с): считается в GUI по
/// приращению `bytes_done` между тиками.
struct FileSpeed {
    last_bytes: u64,
    at: Instant,
    bps: f64,
}

/// Общий первый компонент пути у показанных файлов (корневая папка публичной
/// ссылки). Если он есть у всех файлов и внутри него есть путь — возвращаем
/// его имя, чтобы не показывать корневую папку в списке файлов.
/// Строка плоского списка файлов: папка (со всеми потомками) или файл.
enum FileListRow {
    Dir {
        path: String,
        name: String,
        depth: usize,
        files: Vec<usize>,
    },
    File {
        pos: usize,
        depth: usize,
    },
}

/// Дерево файлов для списка: папки (сворачиваемые) + файлы; у выгрузки — плоско.
fn build_file_rows(
    files: &[yd_core::FileEntry],
    shown: usize,
    is_upload: bool,
    root: Option<&str>,
    collapsed: &HashSet<String>,
    task_id: &str,
) -> Vec<FileListRow> {
    let mut out = Vec::new();
    if is_upload {
        for pos in 0..shown {
            out.push(FileListRow::File { pos, depth: 0 });
        }
        return out;
    }
    let mut dirs: std::collections::BTreeMap<String, Vec<usize>> = Default::default();
    for pos in 0..shown {
        let rel = match root {
            Some(r) => files[pos]
                .local_rel
                .strip_prefix(std::path::Path::new(r))
                .unwrap_or(&files[pos].local_rel)
                .to_string_lossy()
                .into_owned(),
            None => files[pos].local_rel.to_string_lossy().into_owned(),
        };
        let dir = match rel.rsplit_once('\\') {
            Some((d, _)) => d.to_string(),
            None => String::new(),
        };
        dirs.entry(dir).or_default().push(pos);
    }
    if let Some(positions) = dirs.get("") {
        for pos in positions {
            out.push(FileListRow::File {
                pos: *pos,
                depth: 0,
            });
        }
    }
    let mut all_dirs: Vec<String> = Vec::new();
    for k in dirs.keys() {
        let mut cur = k.clone();
        while !cur.is_empty() {
            if !all_dirs.contains(&cur) {
                all_dirs.push(cur.clone());
            }
            cur = match cur.rsplit_once('\\') {
                Some((p, _)) => p.to_string(),
                None => String::new(),
            };
        }
    }
    // Дети сразу после родителя: '\\' считаем меньше любого символа.
    all_dirs.sort_by_key(|s| s.replace('\\', "\u{0}"));
    let is_collapsed = |path: &str| collapsed.contains(&format!("{task_id}|{path}"));
    for d in all_dirs {
        let mut hidden = false;
        let mut cur = d.as_str();
        while let Some((p, _)) = cur.rsplit_once('\\') {
            if is_collapsed(p) {
                hidden = true;
                break;
            }
            cur = p;
        }
        if hidden {
            continue;
        }
        let prefix = format!("{d}\\");
        let mut subtree: Vec<usize> = Vec::new();
        for (k, v) in dirs.iter() {
            if k == &d || k.starts_with(&prefix) {
                subtree.extend(v.iter().copied());
            }
        }
        let depth = d.matches('\\').count();
        let name = d
            .rsplit_once('\\')
            .map(|(_, n)| n.to_string())
            .unwrap_or_else(|| d.clone());
        let collapsed_now = is_collapsed(&d);
        out.push(FileListRow::Dir {
            path: d.clone(),
            name,
            depth,
            files: subtree,
        });
        if !collapsed_now {
            if let Some(positions) = dirs.get(&d) {
                for pos in positions {
                    out.push(FileListRow::File {
                        pos: *pos,
                        depth: depth + 1,
                    });
                }
            }
        }
    }
    out
}

fn common_root<'a>(files: &'a [yd_core::FileEntry], shown: usize) -> Option<&'a str> {
    let mut it = files.iter().take(shown);
    let first = it.next()?;
    let mut c = first.local_rel.components();
    let name = c.next()?.as_os_str().to_str()?;
    if c.next().is_none() {
        return None;
    }
    for f in it {
        let mut c = f.local_rel.components();
        let n = c.next()?.as_os_str().to_str()?;
        if n != name || c.next().is_none() {
            return None;
        }
    }
    Some(name)
}

/// Залитые иконки кнопки «пауза / продолжить»: в наборе Lucide они контурные,
/// а нам нужны сплошные фигуры (fill currentColor — красится text_color).
const ICON_PAUSE_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor"><rect x="5" y="4" width="5" height="16" rx="1.6"/><rect x="14" y="4" width="5" height="16" rx="1.6"/></svg>"#;
const ICON_PLAY_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor"><path d="M7 5.2v13.6a1.3 1.3 0 0 0 2 1.1l10.6-6.8a1.3 1.3 0 0 0 0-2.2L9 4.1A1.3 1.3 0 0 0 7 5.2z"/></svg>"#;
/// Стрелки типа задачи в списке: вниз — скачивание, вверх — выгрузка.
const ICON_DOWN_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor"><path d="M12 21.5 4.2 12.4h4.6V2.5h6.4v9.9h4.6L12 21.5z"/></svg>"#;
const ICON_UP_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor"><path d="M12 2.5l7.8 9.1h-4.6v9.9H9.2v-9.9H4.6L12 2.5z"/></svg>"#;

/// Объём для списка задач — всегда в ГБ (от 1 ГБ — один знак, меньше — два).
fn fmt_gb(n: u64) -> String {
    let gb = n as f64 / (1024.0 * 1024.0 * 1024.0);
    if gb >= 1.0 {
        format!("{gb:.1} ГБ")
    } else {
        format!("{gb:.2} ГБ")
    }
}

/// Запись журнала действий (внизу окна).
struct LogEntry {
    time: String,
    text: String,
    error: bool,
}

/// Флаги задачи для ПКМ-меню (считаются в фоновом потоке снимков).
#[derive(Clone, Copy, Default)]
struct TaskFlags {
    /// Есть хотя бы один готовый файл (для «Проверить хэши»).
    has_done: bool,
    /// Есть недокачанные файлы (для «Докачать» у завершённой задачи).
    can_resume: bool,
}

/// Снимок состояния для GUI, подготовленный вне UI-потока.
struct UiSnapshot {
    tasks: Vec<Task>,
    /// Выбор, для которого прочитана деталь.
    selected: Option<String>,
    detail: Option<TaskDetail>,
    flags: HashMap<String, TaskFlags>,
}

/// Размер окна файлов, которое GUI запрашивает у детали задачи (первая
/// порция). Больше — по кнопке «Показать ещё» (+400, не больше 4000).
const DETAIL_WINDOW: u32 = 400;
const DETAIL_WINDOW_MAX: u32 = 4000;

/// Фоновый поток снимков. Просыпается ПО СОБЫТИЯМ движка (`EngineEvent`:
/// прогресс, изменения файлов, смена статуса), по будильнику из UI (смена
/// выбора, «Показать ещё», действия) или по таймауту-подстраховке (500 мс
/// при активных задачах, 2 с в покое). Читает список задач и ОКНО файлов
/// выбранной задачи и кладёт готовый снимок в слот; UI-поток диск не читает.
fn snapshot_loop(
    svc: Arc<AppService>,
    rt: tokio::runtime::Handle,
    selected_shared: Arc<Mutex<Option<String>>>,
    window_shared: Arc<Mutex<u32>>,
    slot: Arc<Mutex<Option<UiSnapshot>>>,
    mut rx: tokio::sync::mpsc::UnboundedReceiver<()>,
) {
    // События движка вместо опроса по таймеру (раньше будили каждые 250 мс).
    let mut events = svc.engine().subscribe();
    let mut last_snap = Instant::now() - Duration::from_secs(1);
    loop {
        let has_active = slot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|s| {
                s.tasks
                    .iter()
                    .any(|t| t.status.is_active() || matches!(t.status, TaskStatus::Queued | TaskStatus::Scanning))
            })
            .unwrap_or(true);
        let wait = if has_active {
            Duration::from_millis(500)
        } else {
            Duration::from_secs(2)
        };
        rt.block_on(async {
            tokio::select! {
                _ = rx.recv() => {}
                ev = events.recv() => { let _ = ev; }
                _ = tokio::time::sleep(wait) => {}
            }
        });
        // Склеиваем частые события (прогресс/FileChanged): не чаще ~7 раз в секунду.
        let min_gap = Duration::from_millis(150);
        if let Some(rest) = min_gap.checked_sub(last_snap.elapsed()) {
            std::thread::sleep(rest);
        }
        // Сбрасываем накопившиеся события и будильники — снимок один на пачку.
        while events.try_recv().is_ok() {}
        while rx.try_recv().is_ok() {}
        last_snap = Instant::now();
        let selected = selected_shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let window = *window_shared.lock().unwrap_or_else(|e| e.into_inner());
        let tasks = svc.list_tasks().unwrap_or_default();
        // Только окно `0..window`: для 100-тысячной задачи читается и
        // разбирается 400 записей, а не весь список.
        let detail = selected
            .as_ref()
            .and_then(|id| svc.task_detail_page(id, false, 0, window).ok());
        // Флаги для ПКМ-меню — O(1) по счётчикам задачи (пропущенные не
        // входят ни в total_files, ни в done_files):
        //   has_done   — есть готовые файлы;
        //   can_resume — у завершённой задачи есть неготовые (после возврата
        //                файла из «не скачивать» done_files < total_files).
        let mut flags = HashMap::new();
        for t in &tasks {
            if t.kind == TaskKind::Upload {
                continue;
            }
            flags.insert(
                t.id.clone(),
                TaskFlags {
                    has_done: t.done_files > 0,
                    can_resume: t.status == TaskStatus::Completed
                        && t.done_files < t.total_files,
                },
            );
        }
        *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(UiSnapshot {
            tasks,
            selected,
            detail,
            flags,
        });
    }
}

struct Root {
    svc: Arc<AppService>,
    rt: tokio::runtime::Handle,
    url_input: Entity<InputState>,
    /// Папка, выбранная для текущей загрузки через «Другая папка…» (None — по умолчанию).
    dest_choice: Option<PathBuf>,
    /// Настройка «проверять хэши при скачивании» (общая, из AppSettings).
    verify_setting: bool,
    /// Курсор над строкой переключателя проверки хэшей (для подсказки).
    verify_hover: bool,
    tasks: Vec<Task>,
    selected: Option<String>,
    detail: Option<TaskDetail>,
    speed: Option<SpeedCalc>,
    /// Скорости активных файлов выбранной задачи (idx → скорость).
    file_speed: HashMap<u32, FileSpeed>,
    /// Подтверждение удаления: (id задачи, название) — показывается модалка.
    confirm_delete: Option<(String, String)>,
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
    /// Поля ClientID и Client secret приложения OAuth (вход по коду).
    oauth_id_input: Entity<InputState>,
    oauth_secret_input: Entity<InputState>,
    /// Вход по коду: состояние, флаги опроса и слоты фоновых запросов.
    device_state: Option<DeviceState>,
    device_polling: bool,
    device_last_poll: Option<std::time::Instant>,
    device_start_slot: Arc<Mutex<Option<Result<DeviceState, String>>>>,
    device_status_slot: Arc<Mutex<Option<Result<DeviceState, String>>>>,
    /// Результат фонового запроса об аккаунте: Ok(Some) — подключён, Ok(None) — нет токена.
    account_slot: Arc<Mutex<Option<Result<Option<DiskInfo>, String>>>>,
    account_connected: bool,
    /// Токен сохранён (в памяти/диспетчере учётных данных Windows).
    account_token_present: bool,
    account_info: Option<DiskInfo>,
    account_err: Option<String>,
    /// Развёрнута ли в «Настройках» инструкция «Как получить токен?».
    token_help_open: bool,
    /// Открыто окно «Возможности без подключения».
    offline_help_open: bool,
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
    upload_remote_slot: Arc<Mutex<Option<(String, Result<Vec<String>, String>)>>>,
    /// Развёрнут ли список папок на Диске (увеличенная высота окна выбора).
    upload_folders_big: bool,
    /// Скорость задач в списке: id → (прошлые байты, время, байт/с).
    list_spec: HashMap<String, (u64, Instant, f64)>,
    /// Публичные ссылки выгруженных задач: id → ссылки.
    public_links: HashMap<String, Vec<PublicLink>>,
    /// Результат фоновой публикации: (id задачи, ссылки или ошибка).
    publish_slot: Arc<Mutex<Option<(String, Result<Vec<PublicLink>, String>)>>>,
    /// Результат фонового снятия с публикации: (id, результат).
    unpublish_slot: Arc<Mutex<Option<(String, Result<(), String>)>>>,
    /// Результат фонового создания папки на Диске: (путь, результат).
    upload_mkdir_slot: Arc<Mutex<Option<(String, Result<(), String>)>>>,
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
    fn new(
        svc: Arc<AppService>,
        rt: tokio::runtime::Handle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let settings = svc.settings();
        let default_dir = settings.default_download_dir();
        let verify_setting = settings.verify_after_download;
        let log_open = settings.log_open;
        let total_fmt = settings.total_format;
        let files_fmt = settings.files_format;
        let updates_on_start = settings.check_updates_on_start;
        let oauth_id_val = settings.oauth_client_id.clone().unwrap_or_default();
        let oauth_secret_val = settings.oauth_client_secret.clone().unwrap_or_default();

        let url_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Публичная ссылка: disk.yandex.ru/d/… или cloud.mail.ru/…")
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
            InputState::new(window, cx).placeholder("Полный путь к папке, например D:\\Диск\\Загрузки")
        });
        let rename_input = cx.new(|cx| InputState::new(window, cx).placeholder("Название задачи"));
        let upload_new_input = cx.new(|cx| InputState::new(window, cx).placeholder("Название новой папки"));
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
        let resizable_state = cx.new(|_| ResizableState::default());
        let selected_shared: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let window_shared: Arc<Mutex<u32>> = Arc::new(Mutex::new(DETAIL_WINDOW));
        let snap_slot: Arc<Mutex<Option<UiSnapshot>>> = Arc::new(Mutex::new(None));
        let (snap_tx, snap_rx) = tokio::sync::mpsc::unbounded_channel::<()>();

        let mut root = Self {
            svc,
            rt,
            url_input,
            dest_choice: None,
            verify_setting,
            verify_hover: false,
            tasks: Vec::new(),
            selected: None,
            detail: None,
            speed: None,
            file_speed: HashMap::new(),
            confirm_delete: None,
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
            show_ip: Rc::new(Cell::new(false)),
            settings_open: false,
            settings_dir_input,
            resizable_state,
            browsed: Arc::new(Mutex::new(None)),
            token_input,
            oauth_id_input,
            oauth_secret_input,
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
            std::thread::spawn(move || {
                snapshot_loop(svc_w, rt_w, sel_w, win_w, slot_w, snap_rx)
            });
        }
        let _ = root.snap_tx.send(());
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

        root
    }

    /// Добавить запись в журнал внизу окна (ошибки подсвечиваются красным).
    fn push_log(&mut self, text: impl Into<String>) {
        let text = text.into();
        let error = text.starts_with("Ошибка")
            || text.starts_with("Не удалось")
            || text.starts_with("Токен не принят")
            || text.contains("не создана");
        self.log.insert(
            0,
            LogEntry {
                time: chrono::Local::now().format("%H:%M:%S").to_string(),
                text,
                error,
            },
        );
        if self.log.len() > 500 {
            self.log.truncate(500);
        }
    }

    /// Сглаженная скорость каждой активной задачи для строки в списке (байт/с).
    fn update_list_speeds(&mut self) {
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

    fn refresh(&mut self) {
        // Снимок задач/деталей от фонового потока: UI-поток диск (redb) не читает.
        let snap = self.snap_slot.lock().unwrap().take();
        if let Some(s) = snap {
            self.tasks = s.tasks;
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
        self.updates_on_start = st.check_updates_on_start;
        // Результат фоновой проверки обновлений.
        let ures = self.update_slot.lock().unwrap().take();
        if let Some(res) = ures {
            self.update_checking = false;
            match &res {
                Ok(u) if u.has_update => self.push_log(format!(
                    "Доступно обновление {}: {}",
                    u.latest, u.url
                )),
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
        if self.selected.is_none() {
            if let Some(t) = self.tasks.first() {
                self.selected = Some(t.id.clone());
                self.sync_selected_and_wake();
            }
        }
        if let Some(id) = self.selected.clone() {
            if self.detail.is_none() && !self.tasks.iter().any(|t| t.id == id) {
                // Задачу удалили — снимаем выбор.
                self.selected = None;
                self.sync_selected_and_wake();
            }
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
        if let Some((dir, res)) = rem {
            if dir == self.upload_cur_dir {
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
    fn update_speed(&mut self) {
        let Some(d) = &self.detail else {
            return;
        };
        let id = d.task.id.clone();
        let bytes = d.task.done_bytes;
        let active = matches!(
            d.task.status,
            TaskStatus::Running | TaskStatus::Scanning | TaskStatus::Verifying | TaskStatus::Queued
        );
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
    fn update_file_speeds(&mut self) {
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
    fn speed_mbits(&self) -> Option<f64> {
        let d = self.detail.as_ref()?;
        let active = matches!(
            d.task.status,
            TaskStatus::Running | TaskStatus::Scanning | TaskStatus::Verifying | TaskStatus::Queued
        );
        if !active {
            return None;
        }
        let s = self.speed.as_ref()?;
        if s.task_id != d.task.id {
            return None;
        }
        Some(s.bps * 8.0 / 1_000_000.0)
    }

    /// Открыть ссылку в браузере по умолчанию.
    fn open_url(&mut self, url: String, cx: &mut Context<Self>) {
        if !url.starts_with("https://") && !url.starts_with("http://") {
            return;
        }
        let _ = std::process::Command::new("explorer.exe").arg(&url).spawn();
        cx.notify();
    }

    /// Начать переименование задачи: поле заполняется текущим названием.
    fn open_rename(&mut self, id: String, title: String, window: &mut Window, cx: &mut Context<Self>) {
        self.rename_input
            .update(cx, |st, cx| st.set_value(title, window, cx));
        self.rename_target = Some(id);
        self.rename_open = true;
        cx.notify();
    }

    fn on_rename_save(&mut self, _: &ClickEvent, _window: &mut Window, cx: &mut Context<Self>) {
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
                    Some(t) => format!("Задача переименована: {t}"),
                    None => "Название сброшено (по умолчанию).".to_string(),
                },
                Err(e) => format!("Ошибка: {e}"),
            };
            pending.lock().unwrap().push(m);
        });
        self.rename_open = false;
        self.rename_target = None;
        cx.notify();
    }

    /// Открыть папку в проводнике Windows (если её ещё нет — сообщить).
    fn open_folder(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if !path.exists() {
            self.push_log(format!("Папка ещё не создана: {}", path.display()));
            cx.notify();
            return;
        }
        let _ = std::process::Command::new("explorer.exe").arg(&path).spawn();
        cx.notify();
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

    /// Сообщить фоновому потоку снимков новый выбор и разбудить его.
    fn sync_selected_and_wake(&self) {
        *self
            .selected_shared
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = self.selected.clone();
        let _ = self.snap_tx.send(());
    }

    fn select(&mut self, id: String, cx: &mut Context<Self>) {
        self.selected = Some(id);
        self.detail = None;
        // Новая задача — снова показываем первое окно файлов.
        self.detail_window = DETAIL_WINDOW;
        *self
            .window_shared
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = DETAIL_WINDOW;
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

    /// Открыть окно «Выгрузка на Диск». `picks` — уже выбранные пути
    /// (например, перетащенные из проводника).
    fn open_upload(&mut self, picks: Option<Vec<PathBuf>>, cx: &mut Context<Self>) {
        let mut v: Vec<PathBuf> = Vec::new();
        if let Some(ps) = picks {
            for p in ps {
                if !v.contains(&p) {
                    v.push(p);
                }
            }
        }
        self.upload_open = true;
        self.upload_picks = v;
        self.upload_dest = "/".to_string();
        self.upload_cur_dir = "/".to_string();
        self.upload_picker_open = false;
        self.upload_folders = None;
        self.upload_folders_err = None;
        self.upload_new_open = false;
        self.upload_folders_big = false;
        self.upload_overwrite = self.svc.settings().overwrite_uploads;
        cx.notify();
    }

    /// Системный диалог выбора файлов или папки (в фоне; результат подхватит тикер).
    fn pick_upload(&self, folder: bool) {
        let slot = self.upload_browse.clone();
        std::thread::spawn(move || {
            let picked = if folder {
                rfd::FileDialog::new().pick_folder().map(|p| vec![p])
            } else {
                rfd::FileDialog::new().pick_files()
            };
            if let Some(v) = picked {
                if !v.is_empty() {
                    *slot.lock().unwrap() = Some(v);
                }
            }
        });
    }

    /// Запросить список подпапок папки на своём Диске (в фоне; результат подхватит тикер).
    fn request_upload_dir(&self, path: &str) {
        let svc = self.svc.clone();
        let slot = self.upload_remote_slot.clone();
        let path = path.to_string();
        self.rt.spawn(async move {
            let res = svc
                .list_remote(&path, 500, 0)
                .await
                .map(|meta| {
                    let mut dirs: Vec<String> = meta
                        .embedded
                        .map(|l| l.items)
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|it| it.is_dir())
                        .filter_map(|it| it.name)
                        .collect();
                    dirs.sort_by_key(|s| s.to_lowercase());
                    dirs
                })
                .map_err(|e| {
                    if e.to_string().contains("не подключён") {
                        "Аккаунт не подключён: вставьте токен в «Настройках».".to_string()
                    } else {
                        format!("список папок: {e}")
                    }
                });
            *slot.lock().unwrap() = Some((path, res));
        });
    }

    /// Перейти в папку в браузере папок на Диске.
    fn upload_goto(&mut self, dir: String, cx: &mut Context<Self>) {
        self.upload_cur_dir = dir.clone();
        self.upload_picker_open = true;
        self.upload_folders = None;
        self.upload_folders_err = None;
        self.upload_new_open = false;
        self.request_upload_dir(&dir);
        cx.notify();
    }

    /// Свернуть/раскрыть браузер папок на Диске.
    fn toggle_upload_picker(&mut self, cx: &mut Context<Self>) {
        if self.upload_picker_open {
            self.upload_picker_open = false;
            self.upload_new_open = false;
            cx.notify();
            return;
        }
        let dir = self.upload_dest.clone();
        self.upload_cur_dir = dir.clone();
        self.upload_picker_open = true;
        self.upload_folders = None;
        self.upload_folders_err = None;
        self.upload_new_open = false;
        self.request_upload_dir(&dir);
        cx.notify();
    }

    /// Создать новую папку внутри текущей на Диске (реальный `create_folder`),
    /// после успеха войти в неё.
    fn create_upload_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.upload_new_input.read(cx).value().trim().to_string();
        let name: String = raw
            .chars()
            .filter(|c| !matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
            .collect();
        let name = name.trim().to_string();
        if name.is_empty() {
            self.push_log("Ошибка: введите название новой папки.");
            cx.notify();
            return;
        }
        let dir = if self.upload_cur_dir == "/" {
            format!("/{name}")
        } else {
            format!("{}/{name}", self.upload_cur_dir)
        };
        self.upload_new_input
            .update(cx, |st, cx| st.set_value("", window, cx));
        let svc = self.svc.clone();
        let slot = self.upload_mkdir_slot.clone();
        self.rt.spawn(async move {
            let res = svc
                .create_remote_folder(&dir)
                .await
                .map_err(|e| e.to_string());
            *slot.lock().unwrap() = Some((dir, res));
        });
        cx.notify();
    }

    /// Запустить выгрузку из окна «Выгрузка на Диск».
    fn submit_upload(&mut self, cx: &mut Context<Self>) {
        if self.upload_picks.is_empty() {
            self.push_log("Ошибка: выберите файлы или папку для выгрузки.");
            cx.notify();
            return;
        }
        let paths = std::mem::take(&mut self.upload_picks);
        let dest = self.upload_dest.clone();
        let overwrite = self.upload_overwrite;
        let first = paths
            .first()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "файлы".to_string());
        self.upload_open = false;
        self.upload_picker_open = false;
        self.upload_new_open = false;
        let ok = format!("Выгрузка запущена: {first} → {dest}");
        self.act(ok, move |svc| async move {
            svc.create_upload(CreateUploadRequest {
                paths,
                dest_dir: dest,
                overwrite: Some(overwrite),
                concurrency: None,
            })
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
        });
        cx.notify();
    }

    /// Опубликовать выгруженную задачу (в фоне; ссылка попадёт в буфер и журнал).
    /// Отметить файлы скачивания «не скачивать» / вернуть в очередь.
    fn set_files_skipped(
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
                pending.lock().unwrap().push(format!(
                    "Ошибка: не удалось изменить выбор файлов: {e}"
                ));
            }
        });
        let _ = self.snap_tx.send(());
        cx.notify();
    }

    /// Показать больше файлов выбранной задачи: окно детали +400 (до 4000).
    fn more_files(&mut self, cx: &mut Context<Self>) {
        let n = (self.detail_window + DETAIL_WINDOW).min(DETAIL_WINDOW_MAX);
        self.detail_window = n;
        *self
            .window_shared
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = n;
        let _ = self.snap_tx.send(());
        cx.notify();
    }

    /// Кнопка «Все» в панели «Скачивать: …» — вернуть к скачиванию все
    /// пропущенные файлы задачи (индексы ищет движок, не окно детали).
    fn unskip_all(&mut self, id: String, cx: &mut Context<Self>) {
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

    fn request_publish(&mut self, id: String, cx: &mut Context<Self>) {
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
    fn request_unpublish(&mut self, id: String, cx: &mut Context<Self>) {
        let svc = self.svc.clone();
        let slot = self.unpublish_slot.clone();
        self.rt.spawn(async move {
            let res = svc.unpublish_task(&id).await.map_err(|e| e.to_string());
            *slot.lock().unwrap() = Some((id, res));
        });
        cx.notify();
    }

    /// Подхватить результаты публикации/снятия (вызывается тикером).
    fn apply_publish(&mut self, cx: &mut Context<Self>) {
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

    /// Начать вход по коду (device flow) из «Настроек».
    fn on_device_start(
        &mut self,
        _ev: &ClickEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.device_polling || self.device_start_slot.lock().unwrap().is_some() {
            return;
        }
        let svc = self.svc.clone();
        let slot = self.device_start_slot.clone();
        self.rt.spawn(async move {
            let res = svc.device_start().await.map_err(|e| e.to_string());
            *slot.lock().unwrap() = Some(res);
        });
        self.device_state = Some(DeviceState {
            state: "pending".into(),
            user_code: None,
            verification_url: None,
            message: Some("Запрос кода у Яндекса…".into()),
        });
        self.device_polling = true;
        self.device_last_poll = None;
        cx.notify();
    }

    fn on_save_token(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let token = self.token_input.read(cx).value().trim().to_string();
        if token.is_empty() {
            self.push_log("Вставьте OAuth-токен Яндекс.Диска.");
            cx.notify();
            return;
        }
        let svc = self.svc.clone();
        let pending = self.pending_msg.clone();
        let account_slot = self.account_slot.clone();
        self.rt.spawn(async move {
            match svc.set_token(&token).await {
                Ok(info) => {
                    pending.lock().unwrap().push(format!("Аккаунт подключён: {}", account_login(&info)));
                    *account_slot.lock().unwrap() = Some(Ok(Some(info)));
                }
                Err(e) => {
                    pending.lock().unwrap().push(format!("Токен не принят: {e}"));
                }
            }
        });
        self.token_input.update(cx, |st, cx| st.set_value("", window, cx));
        cx.notify();
    }

    /// Сохранить ClientID и Client secret приложения OAuth (вход по коду).
    fn on_save_oauth_app(
        &mut self,
        _ev: &ClickEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = self.oauth_id_input.read(cx).value().trim().to_string();
        let secret = self.oauth_secret_input.read(cx).value().trim().to_string();
        let svc = self.svc.clone();
        let pending = self.pending_msg.clone();
        self.rt.spawn(async move {
            let res = svc.update_settings(&SettingsPatch {
                oauth_client_id: Some(id.clone()),
                oauth_client_secret: Some(secret.clone()),
                ..Default::default()
            });
            let m = match res {
                Ok(_) if id.is_empty() => "Данные OAuth-приложения очищены.".to_string(),
                Ok(_) => "Данные OAuth-приложения сохранены.".to_string(),
                Err(e) => format!("Ошибка: не удалось сохранить данные приложения: {e}"),
            };
            pending.lock().unwrap().push(m);
        });
        cx.notify();
    }

    fn on_logout(&mut self, _: &ClickEvent, _window: &mut Window, cx: &mut Context<Self>) {
        self.svc.logout();
        self.account_connected = false;
        self.account_info = None;
        self.account_err = None;
        self.account_token_present = false;
        self.push_log("Аккаунт отключён, токен удалён из Windows.");
        cx.notify();
    }

    /// Выполнить асинхронное действие над сервисом; ошибку показать в баннере.
    fn act<F, Fut>(&self, ok_msg: String, make: F)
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

    /// Свернуть/развернуть журнал и запомнить состояние (в настройках).
    fn toggle_log(&mut self, cx: &mut Context<Self>) {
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

    /// Переключить общую настройку «проверять хэши при скачивании».
    fn on_toggle_verify(&mut self, checked: bool, cx: &mut Context<Self>) {
        self.verify_setting = checked;
        let svc = self.svc.clone();
        let pending = self.pending_msg.clone();
        self.rt.spawn(async move {
            let res = svc.update_settings(&SettingsPatch {
                verify_after_download: Some(checked),
                ..Default::default()
            });
            let m = match res {
                Ok(_) => format!(
                    "Проверка хэшей при скачивании {}.",
                    if checked { "включена" } else { "выключена" }
                ),
                Err(e) => format!("Ошибка: {e}"),
            };
            pending.lock().unwrap().push(m);
        });
        cx.notify();
    }

    /// Переключить настройку «проверять обновления при запуске».
    fn on_toggle_updates(&mut self, checked: bool, cx: &mut Context<Self>) {
        self.updates_on_start = checked;
        let svc = self.svc.clone();
        let pending = self.pending_msg.clone();
        self.rt.spawn(async move {
            let res = svc.update_settings(&SettingsPatch {
                check_updates_on_start: Some(checked),
                ..Default::default()
            });
            let m = match res {
                Ok(_) => format!(
                    "Проверка обновлений при запуске {}.",
                    if checked { "включена" } else { "выключена" }
                ),
                Err(e) => format!("Ошибка: {e}"),
            };
            pending.lock().unwrap().push(m);
        });
        cx.notify();
    }

    /// Запустить фоновую проверку обновлений на GitHub Releases.
    fn spawn_update_check(&mut self) {
        if self.update_checking {
            return;
        }
        self.update_checking = true;
        let svc = self.svc.clone();
        let slot = self.update_slot.clone();
        self.rt.spawn(async move {
            let res = svc.check_updates().await.map_err(|e| e.to_string());
            *slot.lock().unwrap() = Some(res);
        });
    }

    /// Короткая строка-итог проверки обновлений для «Настроек».
    fn update_summary(&self) -> String {
        match &self.update_result {
            None if self.update_checking => "Проверяю…".to_string(),
            None => String::new(),
            Some(Ok(u)) if u.has_update => {
                format!("Доступна новая версия {} (у вас {}).", u.latest, u.current)
            }
            Some(Ok(u)) => format!("У вас последняя версия ({}).", u.current),
            Some(Err(e)) => format!("Не удалось проверить: {e}"),
        }
    }

    fn set_theme(&mut self, mode: ThemeMode, window: &mut Window, cx: &mut Context<Self>) {
        Theme::change(mode, Some(window), cx);
        // Theme::change сбрасывает цвета к встроенной теме — возвращаем палитру макета.
        override_palette(cx, mode.is_dark());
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

    fn on_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
                Ok(id) => format!(
                    "Задача создана: {} (проверка хэшей {})",
                    short_id(&id),
                    if verify { "вкл" } else { "выкл" }
                ),
                Err(e) => format!("Ошибка: {e}"),
            };
            pending.lock().unwrap().push(m);
        });
        self.url_input
            .update(cx, |st, cx| st.set_value("", window, cx));
        cx.notify();
    }

    fn on_save_default_dir(&mut self, _: &ClickEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let dest = self.settings_dir_input.read(cx).value().trim().to_string();
        if dest.is_empty() {
            self.push_log("Впишите путь к папке скачивания по умолчанию.");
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
            pending.lock().unwrap().push(m);
        });
        cx.notify();
    }

    fn on_set_total_format(&mut self, fmt: ByteFormat, cx: &mut Context<Self>) {
        self.total_fmt = fmt;
        self.save_format(Some(fmt), None, cx);
    }

    fn on_set_files_format(&mut self, fmt: ByteFormat, cx: &mut Context<Self>) {
        self.files_fmt = fmt;
        self.save_format(None, Some(fmt), cx);
    }

    fn save_format(
        &self,
        total: Option<ByteFormat>,
        files: Option<ByteFormat>,
        cx: &mut Context<Self>,
    ) {
        let svc = self.svc.clone();
        let pending = self.pending_msg.clone();
        self.rt.spawn(async move {
            let res = svc.update_settings(&SettingsPatch {
                total_format: total,
                files_format: files,
                ..Default::default()
            });
            let m = match res {
                Ok(_) => "Единицы сохранены.".to_string(),
                Err(e) => format!("Ошибка: {e}"),
            };
            pending.lock().unwrap().push(m);
        });
        cx.notify();
    }

    // ---------- Отрисовка ----------

    fn render_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let dark = Theme::global(cx).mode.is_dark();
        let pal = palette(dark);
        // Вся шапка — одна панель: логотип и название, поле ссылки с кнопками,
        // затем растяжка и «Настройки» (подключение — в полоске журнала).
        let mut header = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .px_4()
            .h(px(56.))
            .w_full()
            .min_w_0()
            .bg(pal.panel)
            .border_b_1()
            .border_color(pal.border)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        img(icon_image())
                            .w(px(36.))
                            .h(px(36.))
                            .rounded(px(9.)),
                    )
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::BOLD)
                            .text_color(pal.text)
                            .whitespace_nowrap()
                            .child("Yadirust"),
                    ),
            )
            .child(
                div()
                    .id("url-wrap")
                    .w(px(390.))
                    .min_w_0()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|_, _: &MouseDownEvent, _w, cx| cx.stop_propagation()),
                    )
                    .child(Input::new(&self.url_input)),
            )
            .child(
                Button::new("dest-browse")
                    .label("Куда сохранить…")
                    .tooltip("Папка, куда скачается следующая ссылка. По умолчанию — папка из настроек. Сбросить выбор — крестик рядом с путём.")
                    .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                        this.pick_folder(PickKind::TaskDest);
                        cx.notify();
                    })),
            );
        if let Some(d) = &self.dest_choice {
            header = header.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .max_w(px(220.))
                    .child(
                        div()
                            .id("dest-path")
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .text_color(pal.muted)
                            .tooltip({
                                let full = d.display().to_string();
                                move |window, cx| {
                                    gpui_kit::component::tooltip::Tooltip::new(full.clone())
                                        .build(window, cx)
                                }
                            })
                            .child(format!(
                                "→ {}",
                                ellipsize_start(&d.display().to_string(), 30)
                            )),
                    )
                    .child(
                        Button::new("dest-reset")
                            .ghost()
                            .label("×")
                            .tooltip("Сбросить выбранную папку — скачивать в папку по умолчанию")
                            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                this.dest_choice = None;
                                cx.notify();
                            })),
                    ),
            );
        }
        header
            .child(
                Button::new("add")
                    .primary()
                    .label("Скачать")
                    .on_click(cx.listener(|this, _ev: &ClickEvent, window, cx| {
                        this.on_add(window, cx)
                    })),
            )
            .child(
                Button::new("upload")
                    .label("Выгрузить на Диск…")
                    .on_click(cx.listener(|this, _ev: &ClickEvent, _window, cx| {
                        this.open_upload(None, cx);
                    })),
            )
            .child(div().flex_1())
            .child(
                Button::new("settings")
                    .ghost()
                    .label("Настройки")
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.open_settings(window, cx)
                    })),
            )
            .into_any_element()
    }

    /// Сворачиваемый журнал действий внизу окна (новые записи сверху).
    /// В его полоске — информация о подключении; перепроверка и показ IP —
    /// по правой кнопке мыши, чтобы не мешать клику по полоске (свернуть/развернуть).
    fn render_log(&self, cx: &mut Context<Self>) -> AnyElement {
        let pal = palette(Theme::global(cx).mode.is_dark());
        let open = self.log_open;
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
        let conn_entity = cx.entity();
        let header = div()
            .id("log-header")
            .cursor_pointer()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .px_4()
            .py_2()
            .hover(|s| s.bg(pal.card))
            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| this.toggle_log(cx)))
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.muted)
                    .child(format!("ЖУРНАЛ · {}", self.log.len())),
            )
            .child(div().flex_1())
            .child(
                div()
                    .id("conn")
                    .px_2()
                    .py_1()
                    .rounded(px(8.))
                    .text_xs()
                    .text_color(pal.muted)
                    .max_w(px(520.))
                    .truncate()
                    .hover(|s| s.text_color(pal.text))
                    .child(conn_text)
                    .context_menu(move |menu, _, _| {
                        let ent = conn_entity.clone();
                        let cell = show_ip_cell.clone();
                        menu.item(
                            PopupMenuItem::new("Проверить подключение").on_click(
                                move |_, _window, cx: &mut App| {
                                    ent.update(cx, |this, cx| {
                                        this.request_connection();
                                        cx.notify();
                                    });
                                },
                            ),
                        )
                        .item(
                            PopupMenuItem::new(show_ip_label).on_click(move |_, _, _| {
                                cell.set(!cell.get());
                            }),
                        )
                    }),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(pal.muted)
                    .child(if open { "Свернуть" } else { "Развернуть" }),
            );
        let mut panel = div()
            .w_full()
            .flex()
            .flex_col()
            .bg(pal.panel)
            .border_t_1()
            .border_color(pal.border)
            .child(header);
        if open {
            let mut list = div()
                .id("log-list")
                .flex()
                .flex_col()
                .h(px(150.))
                .w_full()
                .overflow_y_scroll()
                .px_4()
                .pb_2();
            if self.log.is_empty() {
                list = list.child(div().text_xs().text_color(pal.muted).child("Пока пусто."));
            }
            for e in &self.log {
                list = list.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_start()
                        .gap_2()
                        .py_1()
                        .child(
                            div()
                                .w(px(56.))
                                .flex_none()
                                .font_family("Consolas")
                                .text_xs()
                                .text_color(pal.muted)
                                .child(e.time.clone()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_xs()
                                .whitespace_normal()
                                .text_color(if e.error { pal.err } else { pal.text })
                                .child(e.text.clone()),
                        ),
                );
            }
            panel = panel.child(list);
        }
        panel.into_any_element()
    }

    fn render_master(&self, cx: &mut Context<Self>) -> AnyElement {
        let dark = Theme::global(cx).mode.is_dark();
        let pal = palette(dark);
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
                    .text_color(pal.muted)
                    .child("Задач пока нет. Вставьте ссылку в шапке и нажмите «Скачать»."),
            );
        }
        for (i, t) in self.tasks.iter().enumerate() {
            let sel_id = t.id.clone();
            let selected = self.selected.as_deref() == Some(t.id.as_str());
            let pct = (t.progress_fraction() * 100.0) as f32;
            let status = t.status;
            let sc = task_status_color(status, pal);
            let title = task_title(t);
            let click = cx.listener(move |this, _: &ClickEvent, _w, cx| this.select(sel_id.clone(), cx));

            // Плашка-стрелка типа задачи: ↓ — скачивание (зелёная),
            // ↑ — выгрузка (цвет акцента).
            let is_upload_task = t.kind == yd_core::TaskKind::Upload;
            let (badge_bg, badge_fg, badge_svg) = if is_upload_task {
                (pal.accent.opacity(0.14), pal.accent, ICON_UP_SVG)
            } else {
                (pal.ok.opacity(0.16), pal.ok, ICON_DOWN_SVG)
            };
            let badge = div()
                .flex_none()
                .w(px(22.))
                .h(px(22.))
                .rounded(px(7.))
                .bg(badge_bg)
                .flex()
                .items_center()
                .justify_center()
                .child(
                    Icon::default()
                        .data(badge_svg)
                        .with_size(px(12.))
                        .text_color(badge_fg),
                );

            // Строка 1: текст статуса — только там, где он не читается по кнопке
            // (у «качается» и «паузы» состояние показывает иконка ⏸/▶).
            let show_status = !matches!(status, TaskStatus::Running | TaskStatus::Paused);
            let mut line = div().flex().flex_row().items_center().gap_2().child(badge);
            if show_status {
                line = line.child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .whitespace_nowrap()
                        .text_color(sc)
                        .child(task_status_text(status, t.kind == yd_core::TaskKind::Upload)),
                );
            }
            line = line
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text)
                        .child(title.clone()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(pal.muted)
                        .child(format!("{}%", pct as i32)),
                );

            let body = div()
                .flex()
                .flex_col()
                .gap_1()
                .flex_1()
                .min_w_0()
                .child(line)
                .child(
                    Progress::new(SharedString::from(format!("p-{i}")))
                        .value(pct)
                        .color(sc),
                )
                .child({
                    // Объём в списке — всегда в ГБ; справа у активных — скорость.
                    let speed = if t.status.is_active() {
                        match self.list_spec.get(&t.id) {
                            Some((_, _, bps)) if *bps > 0.0 => {
                                let v = bps * 8.0 / 1_000_000.0;
                                if v >= 100.0 {
                                    format!("{v:.0} Мбит/с")
                                } else {
                                    format!("{v:.1} Мбит/с")
                                }
                            }
                            _ => String::new(),
                        }
                    } else {
                        String::new()
                    };
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .text_xs()
                        .text_color(pal.muted)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(format!(
                                    "{} / {} файлов · {} / {}",
                                    t.done_files,
                                    t.total_files,
                                    fmt_gb(t.done_bytes),
                                    fmt_gb(t.total_bytes)
                                )),
                        )
                        .child(div().whitespace_nowrap().child(speed))
                });

            let mut row = div()
                .id(SharedString::from(format!("task-row-{i}")))
                .cursor_pointer()
                .p_2()
                .rounded(px(9.))
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .hover(|s| s.bg(pal.card))
                .on_click(click)
                .child(body);

            // Круглая кнопка «пауза / продолжить» (утверждённый вариант B):
            // тёмная тема — жёлтая заливка с тёмной иконкой, светлая — белая с рамкой.
            let is_active = matches!(
                status,
                TaskStatus::Queued
                    | TaskStatus::Scanning
                    | TaskStatus::Running
                    | TaskStatus::Verifying
            );
            if is_active || status == TaskStatus::Paused {
                let tid = t.id.clone();
                let tname = title.clone();
                let resume = status == TaskStatus::Paused;
                let icon_svg: &'static [u8] = if resume {
                    ICON_PLAY_SVG
                } else {
                    ICON_PAUSE_SVG
                };
                let (btn_bg, btn_border, icon_fg, hover_bg, hover_border) = if dark {
                    (
                        pal.accent,
                        pal.accent,
                        pal.accent_fg,
                        pal.accent.opacity(0.85),
                        pal.accent,
                    )
                } else {
                    (
                        pal.button_bg,
                        pal.field_border,
                        pal.text,
                        pal.button_hover,
                        pal.accent,
                    )
                };
                let toggle = div()
                    .id(SharedString::from(format!("task-toggle-{i}")))
                    .cursor_pointer()
                    .flex_none()
                    .w(px(30.))
                    .h(px(30.))
                    .rounded_full()
                    .border_1()
                    .border_color(btn_border)
                    .bg(btn_bg)
                    .flex()
                    .items_center()
                    .justify_center()
                    .hover(move |s| s.bg(hover_bg).border_color(hover_border))
                    .child(Icon::default().data(icon_svg).with_size(px(15.)).text_color(icon_fg))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                        cx.stop_propagation();
                        let tid = tid.clone();
                        let ok = if resume {
                            format!("Продолжено: {tname}")
                        } else {
                            format!("Пауза: {tname}")
                        };
                        this.act(ok, move |svc| async move {
                            if resume {
                                svc.resume(&tid).await.map_err(|e| e.to_string())
                            } else {
                                svc.pause(&tid).await.map_err(|e| e.to_string())
                            }
                        });
                        cx.notify();
                    }));
                row = row.child(toggle);
            }

            row = if selected {
                row.bg(pal.detail).border_1().border_color(pal.border)
            } else {
                row.bg(pal.panel)
            };
            // Контекстное меню по ПКМ: все действия задачи без перехода в деталь.
            let row = {
                let menu_ent = cx.entity();
                let m_id = t.id.clone();
                let m_title = title.clone();
                let m_upload = is_upload_task;
                let m_published = self.public_links.contains_key(&t.id);
                let m_pub_url = self
                    .public_links
                    .get(&t.id)
                    .and_then(|v| v.first())
                    .map(|l| l.url.clone());
                let m_dir = t.dest_dir.clone();
                let m_flags = self.task_flags.get(&t.id).copied().unwrap_or_default();
                let m_status = status;
                row.context_menu(move |mut menu, _, _| {
                    let e = menu_ent.clone();
                    let id = m_id.clone();
                    let name = m_title.clone();
                    if m_status.is_active() {
                        let (e1, id1, name1) = (e.clone(), id.clone(), name.clone());
                        menu = menu.item(PopupMenuItem::new("Пауза").on_click(
                            move |_, _w, cx: &mut App| {
                                let (e1, id1, name1) = (e1.clone(), id1.clone(), name1.clone());
                                e1.update(cx, |this, cx| {
                                    this.act(format!("Пауза: {name1}"), move |svc| async move {
                                        svc.pause(&id1).await.map_err(|err| err.to_string())
                                    });
                                    cx.notify();
                                });
                            },
                        ));
                    }
                    let menu_resume = (m_status == TaskStatus::Paused
                        || m_status == TaskStatus::Failed)
                        || (m_status == TaskStatus::Completed && !m_upload && m_flags.can_resume);
                    if menu_resume {
                        let (e1, id1, name1) = (e.clone(), id.clone(), name.clone());
                        let resume_label = if m_status == TaskStatus::Completed {
                            "Докачать"
                        } else {
                            "Продолжить"
                        };
                        menu = menu.item(PopupMenuItem::new(resume_label).on_click(
                            move |_, _w, cx: &mut App| {
                                let (e1, id1, name1) = (e1.clone(), id1.clone(), name1.clone());
                                e1.update(cx, |this, cx| {
                                    this.act(format!("Продолжено: {name1}"), move |svc| async move {
                                        svc.resume(&id1).await.map_err(|err| err.to_string())
                                    });
                                    cx.notify();
                                });
                            },
                        ));
                    }
                    if !m_status.is_active()
                        && !m_upload
                        && !matches!(m_status, TaskStatus::Queued | TaskStatus::Scanning)
                    {
                        let e1 = e.clone();
                        let dir = m_dir.clone();
                        menu = menu.item(PopupMenuItem::new("Открыть папку").on_click(
                            move |_, _w, cx: &mut App| {
                                let (e1, dir) = (e1.clone(), dir.clone());
                                e1.update(cx, |this, cx| {
                                    this.open_folder(dir, cx);
                                });
                            },
                        ));
                    }
                    let has_done = m_flags.has_done;
                    if !m_status.is_active() && !m_upload && has_done {
                        let (e1, id1, name1) = (e.clone(), id.clone(), name.clone());
                        menu = menu.item(PopupMenuItem::new("Проверить хэши").on_click(
                            move |_, _w, cx: &mut App| {
                                let (e1, id1, name1) = (e1.clone(), id1.clone(), name1.clone());
                                e1.update(cx, |this, cx| {
                                    this.act(
                                        format!("Проверка хэшей запущена: {name1}"),
                                        move |svc| async move {
                                            svc.verify(&id1).await.map_err(|err| err.to_string())
                                        },
                                    );
                                    cx.notify();
                                });
                            },
                        ));
                    }
                    if m_upload && m_status == TaskStatus::Completed {
                        let (e1, id1) = (e.clone(), id.clone());
                        menu = menu.item(PopupMenuItem::new("Получить ссылку").on_click(
                            move |_, _w, cx: &mut App| {
                                let (e1, id1) = (e1.clone(), id1.clone());
                                e1.update(cx, |this, cx| {
                                    this.request_publish(id1, cx);
                                });
                            },
                        ));
                        let e2 = e.clone();
                        let dir = m_dir.clone();
                        menu = menu.item(PopupMenuItem::new("Открыть папку").on_click(
                            move |_, _w, cx: &mut App| {
                                let (e2, dir) = (e2.clone(), dir.clone());
                                e2.update(cx, |this, cx| {
                                    this.open_folder(dir, cx);
                                });
                            },
                        ));
                        if let Some(url) = &m_pub_url {
                            let e3 = e.clone();
                            let u = url.clone();
                            menu = menu.item(PopupMenuItem::new("Открыть ссылку").on_click(
                                move |_, _w, cx: &mut App| {
                                    let (e3, u) = (e3.clone(), u.clone());
                                    e3.update(cx, |this, cx| {
                                        this.open_url(u, cx);
                                    });
                                },
                            ));
                        }
                        if m_published {
                            let (e1, id1) = (e.clone(), id.clone());
                            menu = menu.item(PopupMenuItem::new("Снять с публикации").on_click(
                                move |_, _w, cx: &mut App| {
                                    let (e1, id1) = (e1.clone(), id1.clone());
                                    e1.update(cx, |this, cx| {
                                        this.request_unpublish(id1, cx);
                                    });
                                },
                            ));
                        }
                    }
                    let (e1, id1, name1) = (e.clone(), id.clone(), name.clone());
                    menu = menu.item(PopupMenuItem::new("Удалить").on_click(
                        move |_, _w, cx: &mut App| {
                            let (e1, id1, name1) = (e1.clone(), id1.clone(), name1.clone());
                            e1.update(cx, |this, cx| {
                                this.confirm_delete = Some((id1, name1));
                                cx.notify();
                            });
                        },
                    ));
                    menu
                })
            };
            list = list.child(row);
        }
        div()
            .w_full()
            .h_full()
            .min_w_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(pal.panel)
            .child(
                div()
                    .px_4()
                    .pt_3()
                    .pb_2()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.muted)
                    .child(format!("ЗАДАЧИ · {}", self.tasks.len())),
            )
            .child(div().flex_1().min_h_0().px_2().pb_2().child(list))
            .child(
                // Сюда перетаскивают файлы/папки из проводника (или клик — выбрать вручную).
                div()
                    .id("drop-hint")
                    .cursor_pointer()
                    .mx_2()
                    .mb_2()
                    .px_3()
                    .h(px(116.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_1()
                    .rounded(px(10.))
                    .border_1()
                    .border_dashed()
                    .border_color(pal.field_border)
                    .bg(pal.card)
                    .text_xs()
                    .text_color(pal.muted)
                    .hover(|s| s.border_color(pal.accent))
                    .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| this.open_upload(None, cx)))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text)
                            .child("Перетащите файлы или папки сюда"),
                    )
                    .child("выгрузка на Диск · или нажмите, чтобы выбрать"),
            )
            .into_any_element()
    }

    fn render_actions(
        &self,
        status: TaskStatus,
        id: &str,
        name: &str,
        has_done: bool,
        can_resume: bool,
        is_upload: bool,
        open_dir: PathBuf,
        pub_url: Option<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active = matches!(
            status,
            TaskStatus::Queued | TaskStatus::Scanning | TaskStatus::Running | TaskStatus::Verifying
        );
        // Проверять хэши есть смысл только когда уже есть готовые файлы.
        let can_verify = !active && has_done;
        let has_pub_links = pub_url.is_some();
        let mut row = div().flex().flex_row().items_center().gap_2();
        let name = name.to_string();

        if active {
            let id = id.to_string();
            let name = name.clone();
            row = row.child(
                Button::new("act-pause")
                    .label("Пауза")
                    .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                        let id = id.clone();
                        let ok = format!("Пауза: {name}");
                        this.act(ok, move |svc| async move {
                            svc.pause(&id).await.map_err(|e| e.to_string())
                        });
                        cx.notify();
                    })),
            );
        }
        if (status == TaskStatus::Paused || status == TaskStatus::Failed || can_resume)
            && !active
        {
            let id = id.to_string();
            let name = name.clone();
            row = row.child(
                Button::new("act-resume")
                    .primary()
                    .label(if status == TaskStatus::Completed {
                        "Докачать"
                    } else {
                        "Продолжить"
                    })
                    .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                        let id = id.clone();
                        let ok = format!("Продолжено: {name}");
                        this.act(ok, move |svc| async move {
                            svc.resume(&id).await.map_err(|e| e.to_string())
                        });
                        cx.notify();
                    })),
            );
        }
        // «Открыть папку» — справа от «Продолжить», для скачанных (файлы уже на диске).
        if !active && !is_upload && !matches!(status, TaskStatus::Queued | TaskStatus::Scanning) {
            let dir = open_dir.clone();
            row = row.child(
                Button::new("act-open-folder")
                    .label("Открыть папку")
                    .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                        this.open_folder(dir.clone(), cx)
                    })),
            );
        }
        if can_verify {
            let id = id.to_string();
            let name = name.clone();
            row = row.child(
                Button::new("act-verify")
                    .label("Проверить хэши")
                    .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                        let id = id.clone();
                        let ok = format!("Проверка хэшей запущена: {name}");
                        this.act(ok, move |svc| async move {
                            svc.verify(&id).await.map_err(|e| e.to_string())
                        });
                        cx.notify();
                    })),
            );
        }
        // Публичная ссылка у завершённой выгрузки — в том же ряду, перед «Удалить».
        if is_upload && status == TaskStatus::Completed {
            let pid = id.to_string();
            row = row.child(
                Button::new("publish-task")
                    .label("Получить ссылку")
                    .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                        this.request_publish(pid.clone(), cx);
                    })),
            );
            let dir_up = open_dir.clone();
            row = row.child(
                Button::new("act-open-folder-upload")
                    .label("Открыть папку")
                    .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                        this.open_folder(dir_up.clone(), cx)
                    })),
            );
            if let Some(url) = &pub_url {
                let u = url.clone();
                row = row.child(
                    Button::new("act-open-link")
                        .label("Открыть ссылку")
                        .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                            this.open_url(u.clone(), cx)
                        })),
                );
            }
            if has_pub_links {
                let uid = id.to_string();
                row = row.child(
                    Button::new("unpublish-task")
                        .label("Снять с публикации")
                        .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                            this.request_unpublish(uid.clone(), cx);
                        })),
                );
            }
        }
        let id = id.to_string();
        row = row.child(
            Button::new("act-remove")
                .danger()
                .label("Удалить")
                .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                    this.confirm_delete = Some((id.clone(), name.clone()));
                    cx.notify();
                })),
        );
        row.into_any_element()
    }

    fn render_detail(&self, cx: &mut Context<Self>) -> AnyElement {
        let pal = palette(Theme::global(cx).mode.is_dark());
        let tf = self.total_fmt;
        let ff = self.files_fmt;
        let Some(detail) = &self.detail else {
            return div()
                .w_full()
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(pal.detail)
                .child(
                    div()
                        .text_color(pal.muted)
                        .child(if self.selected.is_some() {
                            "Загрузка…"
                        } else {
                            "Выберите задачу слева или добавьте новую ссылку."
                        }),
                )
                .into_any_element();
        };
        let t = &detail.task;
        let pct = (t.progress_fraction() * 100.0) as f32;
        let status = t.status;
        let sc = task_status_color(status, pal);
        let remaining = t.total_bytes.saturating_sub(t.done_bytes);
        let speed_text = match self.speed_mbits() {
            Some(v) if v >= 100.0 => format!("{v:.0} Мбит/с"),
            Some(v) => format!("{v:.1} Мбит/с"),
            None => "—".to_string(),
        };
        let dest = t.dest_dir.clone();
        let link_url = task_url(t);
        let title_text = task_title(t);
        let is_upload = t.kind == yd_core::TaskKind::Upload;

        let mut col = div()
            .w_full()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_4()
            .overflow_hidden()
            .bg(pal.detail)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_lg()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(pal.text)
                                            .child(title_text.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .whitespace_nowrap()
                                            .text_color(sc)
                                            .child(task_status_text(status, is_upload)),
                                    ),
                            )
                            .child(match &t.source {
                                yd_core::TaskSource::LocalPaths { dest_dir, .. } => div()
                                    .text_xs()
                                    .text_color(pal.muted)
                                    .truncate()
                                    .child(format!("На Диск: {dest_dir}"))
                                    .into_any_element(),
                                _ => div()
                                    .id("open-link")
                                    .cursor_pointer()
                                    .text_xs()
                                    .text_color(pal.muted)
                                    .truncate()
                                    .hover(|s| s.text_color(pal.accent))
                                    .child(source_short(&link_url))
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                                        this.open_url(link_url.clone(), cx)
                                    }))
                                    .into_any_element(),
                            }),
                    )
                    .child({
                        let id = t.id.clone();
                        let title = title_text.clone();
                        Button::new("rename-task")
                            .ghost()
                            .label("Переименовать")
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.open_rename(id.clone(), title.clone(), window, cx)
                            }))
                    }),
            );
        if self.rename_open && self.rename_target.as_deref() == Some(t.id.as_str()) {
            col = col.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .id("rename-wrap")
                            .flex_1()
                            .min_w_0()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|_, _: &MouseDownEvent, _w, cx| cx.stop_propagation()),
                            )
                            .child(Input::new(&self.rename_input)),
                    )
                    .child(
                        Button::new("rename-save")
                            .primary()
                            .label("Сохранить")
                            .on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
                                this.on_rename_save(ev, window, cx)
                            })),
                    )
                    .child(
                        Button::new("rename-cancel")
                            .label("Отмена")
                            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                this.rename_open = false;
                                this.rename_target = None;
                                cx.notify();
                            })),
                    ),
            );
        }
        col = col
            .child(Progress::new("detail-progress").value(pct).color(sc))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_sm()
                            .text_color(pal.muted)
                            .child(format!(
                                "{}% · {} из {}",
                                pct as i32,
                                tf.format_counter(t.done_bytes),
                                tf.format_counter(t.total_bytes)
                            )),
                    ),
            );

        // Карточки-статистика как в макете C.
        let stat = |value: String, label: &str| {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .flex_1()
                .min_w_0()
                .bg(pal.card)
                .border_1()
                .border_color(pal.card_border)
                .rounded(px(10.))
                .px_3()
                .py_2()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text)
                        .truncate()
                        .child(value),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(pal.muted)
                        .whitespace_nowrap()
                        .child(label.to_string()),
                )
        };
        col = col
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_2()
                    .child(stat(
                        tf.format_counter(t.done_bytes),
                        if is_upload { "выгружено" } else { "скачано" },
                    ))
                    .child(stat(tf.format_counter(remaining), "осталось"))
                    .child(stat(
                        format!("{} из {}", t.done_files, t.total_files),
                        "файлов скачано",
                    ))
                    .child(stat(speed_text, "скорость")),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(pal.muted)
                            .whitespace_nowrap()
                            .child("Папка:"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(pal.text)
                            .whitespace_normal()
                            .child(dest.display().to_string()),
                    ),
            );
        if let Some(e) = &t.error {
            col = col.child(div().text_sm().text_color(pal.err).child(e.clone()));
        }
        let has_done = !is_upload
            && detail.files.iter().any(|f| f.status == FileStatus::Done);
        // Завершённая задача, из которой файлы вернули в очередь: показать «Докачать».
        let can_resume = !is_upload
            && detail.files.iter().any(|f| {
                matches!(
                    f.status,
                    FileStatus::Pending | FileStatus::Paused | FileStatus::Failed
                )
            });
        col = col.child(self.render_actions(
            status,
            &t.id,
            &title_text,
            has_done,
            can_resume,
            is_upload,
            dest.clone(),
            self.public_links
                .get(&t.id)
                .and_then(|v| v.first())
                .map(|l| l.url.clone()),
            cx,
        ));
        // Публичная ссылка для завершённой выгрузки: «Получить ссылку» (в буфер) /
        // «Снять с публикации»; ссылки кликабельны, ПКМ — скопировать.
        if is_upload && status == TaskStatus::Completed {
            let mut pblock = div().flex().flex_col().gap_1();
            if let Some(links) = self.public_links.get(&t.id) {
                for (i, l) in links.iter().enumerate() {
                    let url = l.url.clone();
                    pblock = pblock.child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .text_xs()
                            .child(
                                div()
                                    .whitespace_nowrap()
                                    .text_color(pal.muted)
                                    .child(l.path.clone()),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("publink-{i}")))
                                    .cursor_pointer()
                                    .text_color(pal.accent)
                                    .hover(|s| s.underline())
                                    .min_w_0()
                                    .truncate()
                                    .child(l.url.clone())
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                                        this.open_url(url.clone(), cx)
                                    }))
                                    .context_menu({
                                        let u = l.url.clone();
                                        move |menu, _, _| {
                                            let u = u.clone();
                                            menu.item(PopupMenuItem::new("Скопировать ссылку").on_click(
                                                move |_, _window, cx: &mut App| {
                                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                                        u.clone(),
                                                    ));
                                                },
                                            ))
                                        }
                                    }),
                            )
                            .child(
                                div()
                                    .whitespace_nowrap()
                                    .text_color(pal.muted)
                                    .child("клик — открыть, ПКМ — скопировать"),
                            ),
                    );
                }
            } else {
                pblock = pblock.child(
                    div()
                        .text_xs()
                        .text_color(pal.muted)
                        .whitespace_normal()
                        .child("Публичная ссылка на выгруженную папку или файл: нажмите «Получить ссылку» — она скопируется в буфер."),
                );
            }
            col = col.child(pblock);
        }
        // Файлы: карточка-таблица (путь, размер, прогресс, скорость, статус).
        let mut rows = div()
            .id("files")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        // Окно файлов (до `DETAIL_WINDOW`, дальше — «Показать ещё»): в detail.files
        // уже только окно, а не весь список задачи.
        let shown = detail.files.len();
        let root = common_root(&detail.files, shown);
        // Пропущенные файлы: панель «Скачивать: …» с кнопкой «Все». Счётчики —
        // из задачи (пропущенные не входят в total_files/total_bytes), поэтому
        // панель верна и при окне файлов; «Все» возвращает ВСЕ пропущенные
        // файлы задачи (индексы ищет движок, а не окно детали).
        if !is_upload && t.skipped_files > 0 {
            let live = t.total_files;
            let all_files = t.total_files + t.skipped_files;
            let live_bytes = t.total_bytes;
            let tid_all = t.id.clone();
            col = col.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .mb_2()
                    .text_xs()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text)
                            .child(format!(
                                "Скачивать: {} из {} файлов · {}",
                                live,
                                all_files,
                                ff.format_size(live_bytes)
                            )),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("files-all")
                            .label("Все")
                            .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                                this.unskip_all(tid_all.clone(), cx);
                            })),
                    ),
            );
        }
        if !detail.files.is_empty() {
            // Шапка таблицы.
            rows = rows.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_1()
                    .bg(pal.card)
                    .border_b_1()
                    .border_color(pal.border_soft)
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.muted)
                    .child(if is_upload {
                        div().into_any_element()
                    } else {
                        div().w(px(22.)).into_any_element()
                    })
                    .child(div().flex_1().min_w_0().child("ПУТЬ"))
                    .child(div().w(px(84.)).flex().justify_end().child("РАЗМЕР"))
                    .child(div().w(px(150.)).child("ПРОГРЕСС"))
                    .child(div().w(px(84.)).flex().justify_end().child("СКОРОСТЬ"))
                    .child(div().w(px(92.)).flex().justify_end().child("СТАТУС")),
            );
        } else {
            rows = rows.child(
                div()
                    .px_3()
                    .py_3()
                    .text_color(pal.muted)
                    .child("Список файлов ещё не получен (идёт обход)."),
            );
        }
        let display_rows = build_file_rows(
            &detail.files,
            shown,
            is_upload,
            root,
            &self.collapsed_dirs,
            &t.id,
        );
        for item in &display_rows {
            let (f, depth) = match item {
                FileListRow::Dir {
                    path,
                    name,
                    depth,
                    files: dpos,
                } => {
                    let d_key = format!("{}|{}", t.id, path);
                    let is_col = self.collapsed_dirs.contains(&d_key);
                    let d_files: Vec<&yd_core::FileEntry> =
                        dpos.iter().map(|p| &detail.files[*p]).collect();
                    let total_sz: u64 = d_files.iter().map(|f| f.size).sum();
                    let done_sz: u64 = d_files.iter().map(|f| f.bytes_done.min(f.size)).sum();
                    let frac = if total_sz > 0 {
                        done_sz as f32 / total_sz as f32
                    } else {
                        0.0
                    };
                    let skippable: Vec<u32> = d_files
                        .iter()
                        .filter(|f| f.status != FileStatus::Done)
                        .map(|f| f.idx)
                        .collect();
                    let skipped_idx: Vec<u32> = d_files
                        .iter()
                        .filter(|f| f.status == FileStatus::Skipped)
                        .map(|f| f.idx)
                        .collect();
                    let some_skipped = !skipped_idx.is_empty();
                    let all_skipped =
                        !skippable.is_empty() && skipped_idx.len() == skippable.len();
                    let all_done = d_files.iter().all(|f| f.status == FileStatus::Done);
                    let (st_text, st_color) = if all_done {
                        ("готово", pal.ok)
                    } else if all_skipped {
                        ("пропущен", pal.muted)
                    } else if d_files.iter().any(|f| f.status == FileStatus::Downloading) {
                        ("качается", pal.run)
                    } else if d_files.iter().any(|f| f.status == FileStatus::Failed) {
                        ("ошибка", pal.err)
                    } else {
                        ("—", pal.muted)
                    };
                    let (chk_bg, chk_bd, chk_fg, chk_txt) = if all_done {
                        (pal.border, pal.muted, pal.muted, "✓")
                    } else if some_skipped && !all_skipped {
                        (pal.detail, pal.accent, pal.accent, "−")
                    } else if all_skipped {
                        (pal.detail, pal.muted, pal.accent_fg, "")
                    } else {
                        (pal.accent, pal.accent, pal.accent_fg, "✓")
                    };
                    let chk_el = div()
                        .w(px(15.))
                        .h(px(15.))
                        .rounded(px(4.))
                        .border_1()
                        .border_color(chk_bd)
                        .bg(chk_bg)
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_xs()
                        .text_color(chk_fg)
                        .child(chk_txt);
                    let cell = if skippable.is_empty() {
                        div()
                            .w(px(22.))
                            .flex()
                            .justify_center()
                            .opacity(0.4)
                            .child(chk_el)
                            .into_any_element()
                    } else {
                        let tid = t.id.clone();
                        let (idx_set, target) = if some_skipped {
                            (skipped_idx.clone(), false)
                        } else {
                            (skippable.clone(), true)
                        };
                        div()
                            .id(SharedString::from(format!("dir-chk-{}-{}", t.id, path)))
                            .cursor_pointer()
                            .w(px(22.))
                            .flex()
                            .justify_center()
                            .child(chk_el)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                                this.set_files_skipped(tid.clone(), idx_set.clone(), target, cx);
                            }))
                            .into_any_element()
                    };
                    let mut bar = div()
                        .w(px(100.))
                        .h(px(4.))
                        .rounded(px(2.))
                        .bg(pal.border)
                        .overflow_hidden();
                    if frac > 0.0 {
                        bar = bar.child(
                            div()
                                .h_full()
                                .w(relative(frac.clamp(0.0, 1.0)))
                                .bg(pal.muted)
                                .rounded(px(2.)),
                        );
                    }
                    let toggle_key = d_key.clone();
                    let arrow_el = div()
                        .id(SharedString::from(format!("dir-tog-{}-{}", t.id, path)))
                        .cursor_pointer()
                        .w(px(14.))
                        .text_xs()
                        .text_color(pal.muted)
                        .child(if is_col { "▸" } else { "▾" })
                        .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                            if !this.collapsed_dirs.remove(&toggle_key) {
                                this.collapsed_dirs.insert(toggle_key.clone());
                            }
                            cx.notify();
                        }));
                    let dir_row = div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .pl(px(12. + 22. * (*depth as f32)))
                        .pr(px(12.))
                        .py_2()
                        .border_b_1()
                        .border_color(pal.border_soft)
                        .child(cell)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .child(arrow_el)
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if all_skipped { pal.muted } else { pal.text })
                                        .child(name.clone()),
                                ),
                        )
                        .child(
                            div()
                                .w(px(84.))
                                .flex()
                                .justify_end()
                                .text_xs()
                                .text_color(pal.muted)
                                .whitespace_nowrap()
                                .child(ff.format_size(total_sz)),
                        )
                        .child(
                            div()
                                .w(px(150.))
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .child(bar)
                                .child(
                                    div()
                                        .w(px(36.))
                                        .flex()
                                        .justify_end()
                                        .text_xs()
                                        .text_color(pal.muted)
                                        .child(format!("{}%", (frac * 100.0).round() as i32)),
                                ),
                        )
                        .child(
                            div()
                                .w(px(84.))
                                .flex()
                                .justify_end()
                                .text_xs()
                                .text_color(pal.muted)
                                .child("—"),
                        )
                        .child(
                            div()
                                .w(px(92.))
                                .flex()
                                .justify_end()
                                .text_xs()
                                .text_color(st_color)
                                .child(st_text),
                        );
                    // ПКМ по папке: «Не скачивать папку» / «Скачать папку».
                    if !skippable.is_empty() {
                        let menu_ent = cx.entity();
                        let mid = t.id.clone();
                        let (idx_set, target) = if some_skipped {
                            (skipped_idx.clone(), false)
                        } else {
                            (skippable.clone(), true)
                        };
                        let label = if some_skipped {
                            "Скачать папку"
                        } else {
                            "Не скачивать папку"
                        };
                        rows = rows.child(dir_row.context_menu(move |mut menu, _, _| {
                            let (e1, id1, set1) = (menu_ent.clone(), mid.clone(), idx_set.clone());
                            menu = menu.item(PopupMenuItem::new(label).on_click(
                                move |_, _w, cx: &mut App| {
                                    let (e1, id1, set1) = (e1.clone(), id1.clone(), set1.clone());
                                    e1.update(cx, |this, cx| {
                                        this.set_files_skipped(id1, set1, target, cx);
                                    });
                                },
                            ));
                            menu
                        }));
                    } else {
                        rows = rows.child(dir_row);
                    }
                    continue;
                }
                FileListRow::File { pos, depth } => (&detail.files[*pos], *depth),
            };
            let disp: String = if is_upload {
                // У выгрузки показываем путь на Диске (локальный — в «Папка:»).
                f.remote_path.clone()
            } else if depth > 0 {
                f.local_rel
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| f.local_rel.display().to_string())
            } else {
                match root {
                    Some(r) => f
                        .local_rel
                        .strip_prefix(r)
                        .unwrap_or(&f.local_rel)
                        .display()
                        .to_string(),
                    None => f.local_rel.display().to_string(),
                }
            };
            // Прогресс файла: доля байт и цвет по статусу.
            let frac = if f.size > 0 {
                f.bytes_done.min(f.size) as f32 / f.size as f32
            } else if f.status == FileStatus::Done {
                1.0
            } else {
                0.0
            };
            let pct_text = if f.status == FileStatus::Pending {
                "—".to_string()
            } else {
                format!("{}%", (frac * 100.0).round() as i32)
            };
            let bar_color = file_status_color(f.status, pal);
            let speed_text = if matches!(f.status, FileStatus::Downloading | FileStatus::Uploading) {
                match self.file_speed.get(&f.idx) {
                    Some(s) if s.bps > 0.0 => {
                        let v = s.bps * 8.0 / 1_000_000.0;
                        if v >= 100.0 {
                            format!("{v:.0} Мбит/с")
                        } else {
                            format!("{v:.1} Мбит/с")
                        }
                    }
                    _ => "—".to_string(),
                }
            } else {
                "—".to_string()
            };
            let mut bar = div()
                .w(px(100.))
                .h(px(4.))
                .rounded(px(2.))
                .bg(pal.border)
                .overflow_hidden();
            if frac > 0.0 {
                bar = bar.child(
                    div()
                        .h_full()
                        .w(relative(frac.clamp(0.0, 1.0)))
                        .bg(bar_color)
                        .rounded(px(2.)),
                );
            }
            let skipped_file = f.status == FileStatus::Skipped;
            let mut row_el = div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .pl(px(12. + 22. * (depth as f32)))
                .pr(px(12.))
                .py_2()
                .border_b_1()
                .border_color(pal.border_soft);
            // Галочка: отмечен = скачивать (у скачанных заблокирована).
            if !is_upload {
                let checked = !skipped_file;
                let done = f.status == FileStatus::Done;
                let mut chk = div()
                    .w(px(15.))
                    .h(px(15.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(if checked { pal.accent } else { pal.muted })
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .text_color(if done { pal.muted } else { pal.accent_fg })
                    .child(if checked { "✓" } else { "" });
                if checked {
                    chk = chk.bg(if done { pal.border } else { pal.accent });
                }
                if done {
                    chk = chk.opacity(0.4);
                }
                let cell = div().w(px(22.)).flex().justify_center().child(chk);
                let cell = if done {
                    cell.into_any_element()
                } else {
                    let tid = t.id.clone();
                    let idx = f.idx;
                    let target = !skipped_file;
                    cell.id(SharedString::from(format!("file-chk-{}", f.idx)))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                            this.set_files_skipped(tid.clone(), vec![idx], target, cx);
                        }))
                        .into_any_element()
                };
                row_el = row_el.child(cell);
            }
            row_el = row_el
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family("Consolas")
                            .text_xs()
                            .text_color(if skipped_file { pal.muted } else { pal.text })
                            .child(disp),
                    )
                    .child(
                        div()
                            .w(px(84.))
                            .flex()
                            .justify_end()
                            .text_xs()
                            .text_color(pal.muted)
                            .whitespace_nowrap()
                            .child(ff.format_size(f.size)),
                    )
                    .child(
                        div()
                            .w(px(150.))
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .child(bar)
                            .child(
                                div()
                                    .w(px(36.))
                                    .flex()
                                    .justify_end()
                                    .text_xs()
                                    .text_color(pal.muted)
                                    .child(pct_text),
                            ),
                    )
                    .child(
                        div()
                            .w(px(84.))
                            .flex()
                            .justify_end()
                            .text_xs()
                            .text_color(pal.muted)
                            .whitespace_nowrap()
                            .child(speed_text),
                    )
                    .child(
                        div()
                            .w(px(92.))
                            .flex()
                            .justify_end()
                            .text_xs()
                            .whitespace_nowrap()
                            .text_color(file_status_color(f.status, pal))
                            .child(file_status_text(f.status)),
                    );
            if !is_upload && f.status != FileStatus::Done {
                // ПКМ по файлу: «Не скачивать» / «Скачать» (как в торрент-клиенте).
                let menu_ent = cx.entity();
                let mid = t.id.clone();
                let idx = f.idx;
                let target = !skipped_file;
                let is_skipped = skipped_file;
                rows = rows.child(row_el.context_menu(move |mut menu, _, _| {
                    let label = if is_skipped { "Скачать" } else { "Не скачивать" };
                    let (e1, id1) = (menu_ent.clone(), mid.clone());
                    menu = menu.item(PopupMenuItem::new(label).on_click(
                        move |_, _w, cx: &mut App| {
                            let (e1, id1) = (e1.clone(), id1.clone());
                            e1.update(cx, |this, cx| {
                                this.set_files_skipped(id1, vec![idx], target, cx);
                            });
                        },
                    ));
                    menu
                }));
            } else {
                rows = rows.child(row_el);
            }
            if let Some(e) = &f.error {
                rows = rows.child(
                    div()
                        .px_3()
                        .pb_1()
                        .text_xs()
                        .text_color(pal.err)
                        .child(e.clone()),
                );
            }
        }
        // Показано окно, но файлов больше — «Показать ещё» (+400, до 4000).
        if (detail.total as usize) > shown {
            let remaining = detail.total as usize - shown;
            rows = rows.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .text_xs()
                    .text_color(pal.muted)
                    .child(format!(
                        "…и ещё {remaining} файлов (показаны {shown} из {})",
                        detail.total
                    ))
                    .child(if self.detail_window < DETAIL_WINDOW_MAX {
                        Button::new("files-more")
                            .label("Показать ещё")
                            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                this.more_files(cx);
                            }))
                            .into_any_element()
                    } else {
                        div().into_any_element()
                    }),
            );
        }
        col.child(
            div()
                .pt_1()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.muted)
                .child("ФАЙЛЫ"),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .border_1()
                .border_color(pal.card_border)
                .rounded(px(10.))
                .child(rows),
        )
        .into_any_element()
    }

    /// Модалка подтверждения удаления задачи.
    fn render_confirm(&self, cx: &mut Context<Self>) -> AnyElement {
        let dark = Theme::global(cx).mode.is_dark();
        let pal = palette(dark);
        let panel_bg = if dark { pal.card } else { pal.detail };
        let Some((_id, name)) = self.confirm_delete.clone() else {
            return div().into_any_element();
        };
        div()
            .id("confirm-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .h_full()
            .bg(hsla(0., 0., 0., 0.45))
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                this.confirm_delete = None;
                cx.notify();
            }))
            .child(
                div()
                    .id("confirm-panel")
                    .on_click(cx.listener(|_, _: &ClickEvent, _w, cx| cx.stop_propagation()))
                    .w(px(480.))
                    .max_w(relative(0.9))
                    .bg(panel_bg)
                    .text_color(pal.text)
                    .rounded(px(12.))
                    .border_1()
                    .border_color(pal.border)
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::BOLD)
                            .child("Удалить задачу?"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(pal.text)
                            .whitespace_normal()
                            .child(format!("Точно удалить задачу «{name}»?")),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(pal.muted)
                            .whitespace_normal()
                            .child("Скачанные файлы останутся на диске — удаляется только задача из списка. Недокачанные .part-файлы этой задачи будут удалены."),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("confirm-cancel")
                                    .label("Отмена")
                                    .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                        this.confirm_delete = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("confirm-remove")
                                    .danger()
                                    .label("Удалить")
                                    .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                        if let Some((id, name)) = this.confirm_delete.take() {
                                            let ok = format!(
                                                "Удалено из списка: {name} — скачанные файлы остались на диске"
                                            );
                                            this.act(ok, move |svc| async move {
                                                svc.remove(&id).await.map_err(|e| e.to_string())
                                            });
                                        }
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// Окно «Выгрузка на Диск»: что выгрузить (файлы/папки), папка на Диске
    /// (браузер папок), «Перезаписывать существующие файлы», «Отмена / Выгрузить».
    fn render_upload(&self, cx: &mut Context<Self>) -> AnyElement {
        let dark = Theme::global(cx).mode.is_dark();
        let pal = palette(dark);
        let panel_bg = if dark { pal.card } else { pal.detail };

        let mut panel = div()
            .id("upload-panel")
            .on_click(cx.listener(|_, _: &ClickEvent, _w, cx| cx.stop_propagation()))
            .w(px(560.))
            .max_w(relative(0.92))
            .max_h(relative(0.94))
            .overflow_y_scroll()
            .bg(panel_bg)
            .text_color(pal.text)
            .rounded(px(12.))
            .border_1()
            .border_color(pal.border)
            .p_4()
            .flex()
            .flex_col()
            .gap_3();

        // Заголовок + закрыть.
        panel = panel.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .text_lg()
                        .font_weight(FontWeight::BOLD)
                        .child("Выгрузка на Диск"),
                )
                .child(
                    Button::new("upload-close")
                        .ghost()
                        .label("✕")
                        .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                            this.upload_open = false;
                            this.upload_picker_open = false;
                            this.upload_new_open = false;
                            cx.notify();
                        })),
                ),
        );

        // Что выгрузить.
        let mut block = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Что выгрузить"),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("upload-pick-files")
                            .label("Выбрать файлы…")
                            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                this.pick_upload(false);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("upload-pick-folder")
                            .label("Выбрать папку…")
                            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                this.pick_upload(true);
                                cx.notify();
                            })),
                    ),
            );
        if !self.upload_picks.is_empty() {
            let mut chips = div().flex().flex_row().flex_wrap().gap_1();
            for (i, p) in self.upload_picks.iter().enumerate() {
                chips = chips.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .rounded(px(7.))
                        .border_1()
                        .border_color(pal.card_border)
                        .bg(pal.card)
                        .px_2()
                        .py_1()
                        .text_xs()
                        .child(div().max_w(px(360.)).truncate().child(p.display().to_string()))
                        .child(
                            div()
                                .id(SharedString::from(format!("upload-pick-x-{i}")))
                                .cursor_pointer()
                                .text_color(pal.muted)
                                .hover(|s| s.text_color(pal.err))
                                .child("✕")
                                .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                                    if i < this.upload_picks.len() {
                                        this.upload_picks.remove(i);
                                    }
                                    cx.notify();
                                })),
                        ),
                );
            }
            block = block.child(chips);
        }
        block = block.child(
            div()
                .text_xs()
                .text_color(pal.muted)
                .whitespace_normal()
                .child("Можно выбрать и файлы, и папки — папки обходятся целиком вместе с подпапками."),
        );
        panel = panel.child(block);

        // Папка на Диске (браузер папок твоего Диска).
        let mut dest_block = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Папка на Диске"),
            )
            .child(
                div()
                    .id("upload-dest")
                    .cursor_pointer()
                    .w_full()
                    .h(px(32.))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(pal.field_border)
                    .bg(pal.card)
                    .hover(|s| s.border_color(pal.accent))
                    .child(div().text_color(pal.warn).child("▰"))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(self.upload_dest.clone()),
                    )
                    .child(div().text_xs().text_color(pal.muted).child(if self.upload_picker_open {
                        "свернуть ▴"
                    } else {
                        "изменить ▾"
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                        this.toggle_upload_picker(cx)
                    })),
            );
        if self.upload_picker_open {
            let mut pk = div().flex().flex_col().gap_1();
            // Хлебные крошки.
            let mut crumbs = div()
                .flex()
                .flex_row()
                .items_center()
                .gap_1()
                .flex_wrap()
                .text_xs()
                .text_color(pal.muted)
                .child("Папка:");
            crumbs = crumbs.child(
                div()
                    .id("upload-crumb-root")
                    .cursor_pointer()
                    .text_color(pal.accent)
                    .hover(|s| s.underline())
                    .child("/")
                    .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                        this.upload_goto("/".into(), cx)
                    })),
            );
            let mut acc = String::new();
            for (ci, seg) in self
                .upload_cur_dir
                .split('/')
                .filter(|s| !s.is_empty())
                .enumerate()
            {
                acc.push('/');
                acc.push_str(seg);
                let target = acc.clone();
                crumbs = crumbs
                    .child(div().child("/"))
                    .child(
                        div()
                            .id(SharedString::from(format!("upload-crumb-{ci}")))
                            .cursor_pointer()
                            .text_color(pal.accent)
                            .hover(|s| s.underline())
                            .child(seg.to_string())
                            .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                                this.upload_goto(target.clone(), cx)
                            })),
                    );
            }
            if self.upload_cur_dir == self.upload_dest {
                crumbs = crumbs.child(div().text_color(pal.ok).child("✓ выбрана"));
            }
            pk = pk.child(crumbs);

            // Список подпапок.
            let mut list = div()
                .id("upload-folder-list")
                .flex()
                .flex_col()
                .max_h(if self.upload_folders_big { px(420.) } else { px(180.) })
                .overflow_y_scroll()
                .rounded(px(8.))
                .border_1()
                .border_color(pal.card_border)
                .bg(pal.card);
            if self.upload_cur_dir != "/" {
                let up = parent_dir(&self.upload_cur_dir);
                list = list.child(
                    div()
                        .id("upload-up")
                        .cursor_pointer()
                        .px_3()
                        .py_2()
                        .text_sm()
                        .text_color(pal.muted)
                        .hover(|s| s.bg(pal.button_hover))
                        .child(".. наверх")
                        .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                            this.upload_goto(up.clone(), cx)
                        })),
                );
            }
            if let Some(err) = self.upload_folders_err.clone() {
                list = list.child(
                    div()
                        .px_3()
                        .py_3()
                        .text_xs()
                        .text_color(pal.err)
                        .whitespace_normal()
                        .child(err),
                );
            } else if let Some(folders) = self.upload_folders.clone() {
                if folders.is_empty() {
                    list = list.child(
                        div()
                            .px_3()
                            .py_3()
                            .text_xs()
                            .text_color(pal.muted)
                            .whitespace_normal()
                            .child("Подпапок нет — можно выбрать эту папку или создать новую."),
                    );
                }
                for name in folders {
                    let dir = if self.upload_cur_dir == "/" {
                        format!("/{name}")
                    } else {
                        format!("{}/{name}", self.upload_cur_dir)
                    };
                    let is_chosen = dir == self.upload_dest;
                    let mut row = div()
                        .id(SharedString::from(format!("upload-dir-{dir}")))
                        .cursor_pointer()
                        .px_3()
                        .py_2()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .text_sm()
                        .hover(|s| s.bg(pal.button_hover))
                        .child(div().text_color(pal.warn).child("▰"))
                        .child(div().flex_1().min_w_0().truncate().child(name));
                    if is_chosen {
                        row = row.child(div().text_xs().text_color(pal.ok).child("✓ выбрана"));
                    }
                    let dir2 = dir.clone();
                    list = list.child(row.on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                        this.upload_goto(dir2.clone(), cx)
                    })));
                }
            } else {
                list = list.child(
                    div()
                        .px_3()
                        .py_3()
                        .text_xs()
                        .text_color(pal.muted)
                        .child("Загрузка списка папок…"),
                );
            }
            pk = pk.child(list);

            // Новая папка.
            if self.upload_new_open {
                pk = pk.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .pt_1()
                        .child(
                            div()
                                .id("upload-new-wrap")
                                .flex_1()
                                .min_w_0()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|_, _: &MouseDownEvent, _w, cx| cx.stop_propagation()),
                                )
                                .child(Input::new(&self.upload_new_input)),
                        )
                        .child(
                            Button::new("upload-new-create")
                                .primary()
                                .label("Создать")
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.create_upload_folder(window, cx)
                                })),
                        )
                        .child(
                            Button::new("upload-new-cancel")
                                .ghost()
                                .label("Отмена")
                                .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                    this.upload_new_open = false;
                                    cx.notify();
                                })),
                        ),
                );
            }
            pk = pk.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .pt_1()
                    .child(
                        Button::new("upload-new-open")
                            .ghost()
                            .label("+ Новая папка…")
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.upload_new_open = true;
                                this.upload_new_input
                                    .update(cx, |st, cx| st.set_value("", window, cx));
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("upload-list-size")
                            .ghost()
                            .label(if self.upload_folders_big {
                                "Свернуть список ▴"
                            } else {
                                "Развернуть список ▾"
                            })
                            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                this.upload_folders_big = !this.upload_folders_big;
                                cx.notify();
                            })),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("upload-picker-cancel")
                            .label("Отмена")
                            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                this.upload_picker_open = false;
                                this.upload_new_open = false;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("upload-picker-choose")
                            .primary()
                            .label("Выбрать эту папку")
                            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                this.upload_dest = this.upload_cur_dir.clone();
                                this.upload_picker_open = false;
                                this.upload_new_open = false;
                                let msg = format!("Папка на Диске: {}", this.upload_dest);
                                this.push_log(msg);
                                cx.notify();
                            })),
                    ),
            );
            dest_block = dest_block.child(pk);
        }
        dest_block = dest_block.child(
            div()
                .text_xs()
                .text_color(pal.muted)
                .whitespace_normal()
                .child("Папки берутся из твоего Диска. Зайди в нужную папку и нажми «Выбрать эту папку» — или создай новую (папка создаётся на Диске сразу)."),
        );
        panel = panel.child(dest_block);

        // Перезапись.
        let ow = self.upload_overwrite;
        panel = panel.child(
            Checkbox::new("upload-overwrite")
                .checked(ow)
                .label("Перезаписывать существующие файлы на Диске")
                .on_click(cx.listener(|this, checked: &bool, _w, cx| {
                    this.upload_overwrite = *checked;
                    cx.notify();
                })),
        );

        // Превью.
        let preview = if self.upload_picks.is_empty() {
            "Ничего не выбрано — выберите файлы или папку.".to_string()
        } else {
            let parts: Vec<String> = self
                .upload_picks
                .iter()
                .map(|p| {
                    let name = p
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_else(|| p.display().to_string());
                    if p.is_dir() {
                        format!("папка «{name}»")
                    } else {
                        format!("файл «{name}»")
                    }
                })
                .collect();
            format!("Будет выгружено: {} → {}", parts.join(", "), self.upload_dest)
        };
        panel = panel.child(
            div()
                .text_xs()
                .text_color(pal.muted)
                .whitespace_normal()
                .px_3()
                .py_2()
                .rounded(px(8.))
                .border_1()
                .border_dashed()
                .border_color(pal.card_border)
                .bg(pal.card)
                .child(preview),
        );

        // Кнопки.
        panel = panel.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_end()
                .gap_2()
                .child(
                    Button::new("upload-cancel")
                        .label("Отмена")
                        .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                            this.upload_open = false;
                            this.upload_picker_open = false;
                            this.upload_new_open = false;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("upload-submit")
                        .primary()
                        .label("Выгрузить")
                        .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| this.submit_upload(cx))),
                ),
        );

        div()
            .id("upload-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .h_full()
            .bg(hsla(0., 0., 0., 0.45))
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                this.upload_open = false;
                this.upload_picker_open = false;
                this.upload_new_open = false;
                cx.notify();
            }))
            .child(panel)
            .into_any_element()
    }

    fn render_offline_help(&self, cx: &mut Context<Self>) -> AnyElement {
        let dark = Theme::global(cx).mode.is_dark();
        let pal = palette(dark);
        let panel_bg = if dark { pal.card } else { pal.detail };
        let item = |ok: bool, text: &str| {
            div()
                .flex()
                .flex_row()
                .items_start()
                .gap_2()
                .child(
                    div()
                        .whitespace_nowrap()
                        .text_color(if ok { pal.ok } else { pal.muted })
                        .child(if ok { "✓" } else { "—" }),
                )
                .child(div().flex_1().min_w_0().whitespace_normal().child(text.to_string()))
        };
        div()
            .id("offline-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .h_full()
            .bg(hsla(0., 0., 0., 0.45))
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                this.offline_help_open = false;
                cx.notify();
            }))
            .child(
                div()
                    .id("offline-panel")
                    .on_click(cx.listener(|_, _: &ClickEvent, _w, cx| cx.stop_propagation()))
                    .w(px(560.))
                    .max_w(relative(0.92))
                    .bg(panel_bg)
                    .text_color(pal.text)
                    .rounded(px(12.))
                    .border_1()
                    .border_color(pal.border)
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Что можно делать без подключения аккаунта"),
                            )
                            .child(
                                Button::new("offline-close")
                                    .label("Закрыть")
                                    .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                        this.offline_help_open = false;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .text_xs()
                            .text_color(pal.text)
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Работает без аккаунта"),
                            )
                            .child(item(
                                true,
                                "Скачивание по публичной ссылке Яндекс.Диска (disk.yandex.ru/d/…, yadi.sk/…) — пофайлово, с докачкой, паузой/продолжением и многопоточностью (16 соединений).",
                            ))
                            .child(item(
                                true,
                                "Скачивание по публичной ссылке Облака Mail.ru (cloud.mail.ru/public/…).",
                            ))
                            .child(item(
                                true,
                                "Проверка хэшей скачанных файлов, выбор папки сохранения, очередь задач, скорость и журнал — всё локально.",
                            ))
                            .child(
                                div()
                                    .mt_2()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Требует подключённого аккаунта Яндекс.Диска"),
                            )
                            .child(item(
                                false,
                                "Выгрузка файлов и папок на свой Диск (drag-n-drop или «Загрузить на Диск…»).",
                            ))
                            .child(item(
                                false,
                                "Просмотр и создание папок на своём Диске.",
                            ))
                            .child(item(
                                false,
                                "Публичная ссылка на выгруженное и снятие с публикации.",
                            ))
                            .child(
                                div()
                                    .mt_2()
                                    .text_color(pal.muted)
                                    .whitespace_normal()
                                    .child("Аккаунт нужен только для операций с твоим Диском. Скачивание по публичным ссылкам работает и без него — подключение можно сделать позже в этой же секции."),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn render_help_modal(&self, cx: &mut Context<Self>) -> AnyElement {
        let dark = Theme::global(cx).mode.is_dark();
        let pal = palette(dark);
        let panel_bg = if dark { pal.card } else { pal.detail };
        let link = |id: &'static str, text: &'static str, url: &'static str| {
            div()
                .id(id)
                .cursor_pointer()
                .text_color(pal.accent)
                .hover(|s| s.underline())
                .child(text)
                .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                    this.open_url(url.to_string(), cx)
                }))
                .context_menu(move |menu, _, _| {
                    menu.item(PopupMenuItem::new("Скопировать ссылку").on_click(
                        move |_, _window, cx: &mut App| {
                            cx.write_to_clipboard(ClipboardItem::new_string(url.to_string()));
                        },
                    ))
                })
        };
        let copy_link = |id: &'static str, text: &'static str, url: &'static str| {
            div()
                .id(id)
                .cursor_pointer()
                .text_color(pal.accent)
                .hover(|s| s.underline())
                .child(text)
                .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(url.to_string()));
                    this.push_log(format!("Скопировано в буфер: {text}"));
                }))
                .context_menu(move |menu, _, _| {
                    menu.item(PopupMenuItem::new("Скопировать ссылку").on_click(
                        move |_, _window, cx: &mut App| {
                            cx.write_to_clipboard(ClipboardItem::new_string(url.to_string()));
                        },
                    ))
                })
        };
        let step = |n: &str, text: &str| {
            div()
                .flex()
                .flex_row()
                .items_start()
                .gap_1()
                .child(div().whitespace_nowrap().child(format!("{n}.")))
                .child(div().flex_1().min_w_0().whitespace_normal().child(text.to_string()))
        };
        let hdr = |n: usize, title: &'static str| {
            let open = self.help_sec[n];
            div()
                .id(SharedString::from(format!("help-sec-{n}")))
                .cursor_pointer()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .p_2()
                .rounded(px(6.))
                .bg(pal.panel)
                .border_1()
                .border_color(pal.border)
                .hover(|s| s.bg(pal.card))
                .child(if open { "▾" } else { "▸" })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title.to_string()),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                    this.help_sec[n] = !this.help_sec[n];
                    cx.notify();
                }))
        };

        // 1. Подключение: создание приложения.
        let mut sec0 = div().flex().flex_col().gap_1().pl_2().pr_1();
        sec0 = sec0
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .flex_wrap()
                    .child("Войдите в Яндекс и откройте страницу создания приложения:")
                    .child(link(
                        "help-link-new",
                        "oauth.yandex.ru/client/new",
                        "https://oauth.yandex.ru/client/new",
                    )),
            )
            .child(
                div()
                    .whitespace_normal()
                    .child("На вопрос «Какое приложение хотите создать?» выберите «Для авторизации пользователей» (не «Для доступа к API или отладки»). Окно верификации (Госуслуги) можно закрыть — она не обязательна; на странице разрешения будет пометка «Сервис не верифицирован» — это нормально, токен она выдавать не мешает. Название — любое (например, Yadirust), платформа — «Веб-сервисы», поле «Suggest Hostname» можно оставить пустым."),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .flex_wrap()
                    .child("В «Redirect URI» укажите:")
                    .child(copy_link(
                        "help-link-redirect",
                        "https://oauth.yandex.ru/verification_code",
                        "https://oauth.yandex.ru/verification_code",
                    ))
                    .child("(клик или ПКМ по ссылке — скопировать)."),
            )
            .child(
                div()
                    .whitespace_normal()
                    .child("На шаге «Права доступа к данным пользователей» откройте «Дополнительные» и в поле «Название доступа» введите по очереди (выберите из подсказок выпадающего списка):"),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .flex_wrap()
                    .child(copy_link("help-scope-read", "cloud_api:disk.read", "cloud_api:disk.read"))
                    .child("— чтение всего Диска;")
                    .child(copy_link("help-scope-write", "cloud_api:disk.write", "cloud_api:disk.write"))
                    .child("— запись в любом месте Диска;")
                    .child(copy_link("help-scope-info", "cloud_api:disk.info", "cloud_api:disk.info"))
                    .child("— информация о Диске."),
            )
            .child(
                div()
                    .whitespace_normal()
                    .child("Нажмите «Продолжить», затем на шаге проверки — «Все верно, создать приложение»."),
            )
            .child(step(
                "3",
                "Скопируйте ClientID созданного приложения (в списке приложений или на его странице), а если в кабинете показан Client secret — то и его.",
            ));

        // 2. Вариант 1 — вход по коду.
        let mut sec1 = div().flex().flex_col().gap_1().pl_2().pr_1();
        sec1 = sec1
            .child(step(
                "а",
                "В секции «Приложение OAuth (для входа по коду)» в окне «Настройки» впишите ClientID (и Client secret, если он включён в приложении) и нажмите «Сохранить».",
            ))
            .child(step(
                "б",
                "В секции «Аккаунт Яндекс.Диска» нажмите «Подключить по коду» — появится код из 7 символов и ссылка oauth.yandex.ru/device.",
            ))
            .child(step(
                "в",
                "Откройте ссылку, введите код и нажмите «Разрешить» — аккаунт подключится сам, токен сохранится в диспетчере учётных данных Windows.",
            ))
            .child(
                div()
                    .text_color(pal.muted)
                    .whitespace_normal()
                    .child("Если Яндекс сообщит, что вход по коду для приложения не включён, — используйте вариант 2."),
            );

        // 3. Вариант 2 — токен вручную.
        let mut sec2 = div().flex().flex_col().gap_1().pl_2().pr_1();
        sec2 = sec2
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child("1. Откройте в браузере ссылку (клик или ПКМ — скопировать, затем подставьте свой ClientID вместо ВАШ_CLIENT_ID):")
                    .child(copy_link(
                        "help-link-auth",
                        "oauth.yandex.ru/authorize?response_type=token&client_id=ВАШ_CLIENT_ID",
                        "https://oauth.yandex.ru/authorize?response_type=token&client_id=ВАШ_CLIENT_ID",
                    ))
                    .child("и нажмите «Разрешить»."),
            )
            .child(step(
                "2",
                "После разрешения браузер вернёт на oauth.yandex.ru/verification_code — в адресной строке после access_token= появится токен. Скопируйте его (до символа &) и вставьте в поле в секции «Аккаунт Яндекс.Диска», затем нажмите «Сохранить токен».",
            ))
            .child(
                div()
                    .text_color(pal.muted)
                    .whitespace_normal()
                    .child("Токен хранится в диспетчере учётных данных Windows, а не в файлах программы; удалить его можно кнопкой «Удалить токен из Windows». Если Яндекс перестал принимать токен (истёк срок, смена пароля) — получите новый тем же способом."),
            );

        // 4. Безопасность и риски.
        let mut sec3 = div().flex().flex_col().gap_1().pl_2().pr_1();
        sec3 = sec3
            .child(
                div()
                    .whitespace_normal()
                    .child("Оба способа дают одинаковый по правам токен (cloud_api:disk.write и т.д.), хранится он одинаково — в диспетчере учётных данных Windows, и отзывается одинаково (кнопка «Выйти» в сессии аккаунта или смена пароля в Яндексе)."),
            )
            .child(
                div()
                    .whitespace_normal()
                    .child("Вариант 1 (код) безопаснее: токен идёт напрямую от Яндекса к программе по HTTPS, ты его не видишь и не копируешь — он не попадает в адресную строку, историю браузера, буфер обмена и на скриншоты. Код из 7 символов одноразовый и живёт несколько минут."),
            )
            .child(
                div()
                    .whitespace_normal()
                    .child("Вариант 2 (вручную) менее безопасен: токен виден в адресной строке и проходит через буфер обмена — может остаться в истории браузера или попасть в запись экрана; проще ошибиться при копировании."),
            )
            .child(
                div()
                    .whitespace_normal()
                    .child("Обратная сторона варианта 1: если у приложения включён Client secret, он хранится в настройках программы рядом с ней без шифрования (сам по себе доступ к Диску он не даёт). Если секрет не включён в приложении — вписывать его не нужно."),
            )
            .child(
                div()
                    .whitespace_normal()
                    .child("Если токен попал к постороннему — у него будет доступ к твоему Диску, пока токен не отозван."),
            );

        let mut body = div()
            .id("help-scroll")
            .flex()
            .flex_col()
            .gap_2()
            .overflow_y_scroll()
            .max_h(px(520.))
            .text_xs()
            .text_color(pal.text);
        body = body.child(hdr(0, "1. Подключение — создание приложения"));
        if self.help_sec[0] {
            body = body.child(sec0);
        }
        body = body.child(hdr(1, "2. Вариант 1 — вход по коду (рекомендуется)"));
        if self.help_sec[1] {
            body = body.child(sec1);
        }
        body = body.child(hdr(2, "3. Вариант 2 — токен вручную (запасной)"));
        if self.help_sec[2] {
            body = body.child(sec2);
        }
        body = body.child(hdr(3, "4. Безопасность и риски способов"));
        if self.help_sec[3] {
            body = body.child(sec3);
        }

        div()
            .id("help-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .h_full()
            .bg(hsla(0., 0., 0., 0.45))
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                this.token_help_open = false;
                cx.notify();
            }))
            .child(
                div()
                    .id("help-panel")
                    .on_click(cx.listener(|_, _: &ClickEvent, _w, cx| cx.stop_propagation()))
                    .w(px(640.))
                    .max_w(relative(0.92))
                    .bg(panel_bg)
                    .text_color(pal.text)
                    .rounded(px(12.))
                    .border_1()
                    .border_color(pal.border)
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Как подключить аккаунт Яндекс.Диска"),
                            )
                            .child(
                                Button::new("help-close")
                                    .label("Закрыть")
                                    .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                        this.token_help_open = false;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(body),
            )
            .into_any_element()
    }

    fn render_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let dark = Theme::global(cx).mode.is_dark();
        let pal = palette(dark);
        let panel_bg = if dark { pal.card } else { pal.detail };
        // Наведение на строку переключателя проверки хэшей — показываем подсказку.
        let hover_entity = cx.entity();
        let verify_hover_in = move |hovered: &bool, _w: &mut Window, cx_app: &mut App| {
            let hovered = *hovered;
            hover_entity.update(cx_app, |this, cx| {
                if this.verify_hover != hovered {
                    this.verify_hover = hovered;
                    cx.notify();
                }
            });
        };
        // Ссылка: клик — открыть в браузере, ПКМ — скопировать в буфер.
        let link = |id: &'static str, text: &'static str, url: &'static str| {
            div()
                .id(id)
                .cursor_pointer()
                .text_color(pal.accent)
                .hover(|s| s.underline())
                .child(text)
                .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                    this.open_url(url.to_string(), cx)
                }))
                .context_menu(move |menu, _, _| {
                    menu.item(PopupMenuItem::new("Скопировать ссылку").on_click(
                        move |_, _window, cx: &mut App| {
                            cx.write_to_clipboard(ClipboardItem::new_string(url.to_string()));
                        },
                    ))
                })
        };
        // Секция «Аккаунт Яндекс.Диска».
        let account_section = if self.account_connected {
            // Каким способом подключён аккаунт (вход по коду / токен вручную).
            let method_note = match self.svc.settings().account_auth_method.as_deref() {
                Some("code") => " · подключено по коду",
                Some("token") => " · подключено токеном вручную",
                _ => "",
            };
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
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text)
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
                                .child(format!("{login} · {usage}{method_note}")),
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
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text)
                        .child("Аккаунт Яндекс.Диска"),
                );
            if let Some(e) = &self.account_err {
                col = col.child(div().text_xs().text_color(pal.err).child(e.clone()));
            }
            col = col.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("token-help")
                            .label("Как подключить аккаунт?")
                            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                this.token_help_open = true;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("offline-help")
                            .label("Возможности без подключения")
                            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                this.offline_help_open = true;
                                cx.notify();
                            })),
                    ),
            );
            // Вариант 1 — вход по коду (device flow).
            col = col.child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.text)
                    .child("Вариант 1 — вход по коду (рекомендуется)"),
            );
            col = col.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .id("oauth-id-wrap")
                            .flex_1()
                            .min_w_0()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|_, _: &MouseDownEvent, _w, cx| cx.stop_propagation()),
                            )
                            .child(Input::new(&self.oauth_id_input)),
                    )
                    .child(
                        div()
                            .id("oauth-secret-wrap")
                            .flex_1()
                            .min_w_0()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|_, _: &MouseDownEvent, _w, cx| cx.stop_propagation()),
                            )
                            .child(Input::new(&self.oauth_secret_input)),
                    )
                    .child(
                        Button::new("oauth-app-save")
                            .label("Сохранить")
                            .on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
                                this.on_save_oauth_app(ev, window, cx)
                            })),
                    ),
            );
            col = col.child(
                div()
                    .text_xs()
                    .text_color(pal.muted)
                    .whitespace_normal()
                    .child("ClientID и Client secret приложения с oauth.yandex.ru (секрет — только если он включён в приложении; не обязателен)."),
            );
            let device_ui: AnyElement = match &self.device_state {
                Some(st) if st.state == "pending" && st.user_code.is_some() => div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_3()
                    .bg(pal.card)
                    .border_1()
                    .border_color(pal.card_border)
                    .rounded(px(8.))
                    .child(
                        div()
                            .text_xs()
                            .text_color(pal.muted)
                            .child("Введите этот код на странице Яндекса:"),
                    )
                    .child({
                        let code = st.user_code.clone().unwrap_or_default();
                        let code_for_click = code.clone();
                        let code_for_menu = code.clone();
                        div()
                            .id("device-code")
                            .cursor_pointer()
                            .hover(|s| s.underline())
                            .text_2xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(code)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    code_for_click.clone(),
                                ));
                                this.push_log(format!("Скопировано в буфер: код {code_for_click}"));
                            }))
                            .context_menu(move |menu, _, _| {
                                let code = code_for_menu.clone();
                                menu.item(PopupMenuItem::new("Скопировать код").on_click(
                                    move |_, _window, cx: &mut App| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            code.clone(),
                                        ));
                                    },
                                ))
                            })
                    })
                    .child(
                        div()
                            .text_xs()
                            .text_color(pal.muted)
                            .child("Клик по коду или ПКМ — скопировать."),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .flex_wrap()
                            .child("Откройте")
                            .child(link(
                                "device-link",
                                "oauth.yandex.ru/device",
                                "https://oauth.yandex.ru/device",
                            ))
                            .child("и нажмите «Разрешить»."),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(pal.muted)
                            .whitespace_normal()
                            .child(
                                st.message
                                    .clone()
                                    .unwrap_or_else(|| "Ожидание подтверждения…".into()),
                            ),
                    )
                    .into_any_element(),
                _ => div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        Button::new("device-start")
                            .primary()
                            .label("Подключить по коду")
                            .on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
                                this.on_device_start(ev, window, cx)
                            })),
                    )
                    .child(if let Some(st) = &self.device_state {
                        if st.state == "error" {
                            div()
                                .text_xs()
                                .text_color(pal.err)
                                .whitespace_normal()
                                .child(st.message.clone().unwrap_or_default())
                        } else {
                            div()
                                .text_xs()
                                .text_color(pal.muted)
                                .whitespace_normal()
                                .child("Появится код из 7 символов и ссылка oauth.yandex.ru/device.")
                        }
                    } else {
                        div()
                            .text_xs()
                            .text_color(pal.muted)
                            .whitespace_normal()
                            .child("Появится код из 7 символов и ссылка oauth.yandex.ru/device.")
                    })
                    .into_any_element(),
            };
            col = col.child(device_ui);
            // Вариант 2 — токен вручную.
            col = col.child(
                div()
                    .mt_1()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.text)
                    .child("Вариант 2 — токен вручную (запасной)"),
            );
            col = col.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .id("token-wrap")
                            .flex_1()
                            .min_w_0()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|_, _: &MouseDownEvent, _w, cx| cx.stop_propagation()),
                            )
                            .child(Input::new(&self.token_input)),
                    )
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
                                .text_color(pal.warn)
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
                    .text_color(pal.muted)
                    .child("Не подключено. Токен хранится в диспетчере учётных данных Windows."),
            )
        };
        // Вся секция «Аккаунт Яндекс.Диска» — отдельной карточкой, заметнее.
        let account_section = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .bg(if dark { pal.panel } else { pal.card })
            .border_1()
            .border_color(pal.card_border)
            .rounded(px(8.))
            .child(account_section);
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
                    .bg(panel_bg)
                    .text_color(pal.text)
                    .rounded(px(12.))
                    .border_1()
                    .border_color(pal.border)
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
                                    .text_color(pal.muted)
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
                                            .text_color(pal.muted)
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
                                    .text_color(pal.muted)
                                    .child("Единицы общего счётчика (скачано / осталось / объём)"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child({
                                        let b = Button::new("total-gb").label("ГБ");
                                        let b = if self.total_fmt == ByteFormat::Gb {
                                            b.primary()
                                        } else {
                                            b
                                        };
                                        b.on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                            this.on_set_total_format(ByteFormat::Gb, cx)
                                        }))
                                    })
                                    .child({
                                        let b = Button::new("total-mb").label("МБ");
                                        let b = if self.total_fmt == ByteFormat::Mb {
                                            b.primary()
                                        } else {
                                            b
                                        };
                                        b.on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                            this.on_set_total_format(ByteFormat::Mb, cx)
                                        }))
                                    })
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(pal.muted)
                                            .child(format!("сейчас: {}", self.total_fmt.label())),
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
                                    .text_color(pal.muted)
                                    .child("Единицы размеров файлов в списке"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child({
                                        let b = Button::new("files-gb").label("ГБ");
                                        let b = if self.files_fmt == ByteFormat::Gb {
                                            b.primary()
                                        } else {
                                            b
                                        };
                                        b.on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                            this.on_set_files_format(ByteFormat::Gb, cx)
                                        }))
                                    })
                                    .child({
                                        let b = Button::new("files-mb").label("МБ");
                                        let b = if self.files_fmt == ByteFormat::Mb {
                                            b.primary()
                                        } else {
                                            b
                                        };
                                        b.on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                            this.on_set_files_format(ByteFormat::Mb, cx)
                                        }))
                                    })
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(pal.muted)
                                            .child(format!("сейчас: {}", self.files_fmt.label())),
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
                                    .text_color(pal.muted)
                                    .child("Целостность файлов"),
                            )
                            .child(
                                div()
                                    .relative()
                                    .child(
                                        div()
                                            .id("verify-row")
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap_2()
                                            .on_hover(verify_hover_in)
                                            .child(
                                                Checkbox::new("settings-verify")
                                                    .checked(self.verify_setting)
                                                    .label("Проверять хэши при скачивании (SHA-256 / MD5)")
                                                    .on_click(cx.listener(
                                                        |this, checked: &bool, _w, cx| {
                                                            this.on_toggle_verify(*checked, cx)
                                                        },
                                                    )),
                                            ),
                                    )
                                    .child(if self.verify_hover {
                                        div()
                                            .absolute()
                                            .left(px(0.))
                                            .bottom(px(30.))
                                            .w(px(452.))
                                            .max_w(relative(0.95))
                                            .bg(pal.button_bg)
                                            .border_1()
                                            .border_color(pal.border)
                                            .rounded(px(8.))
                                            .px_3()
                                            .py_2()
                                            .text_xs()
                                            .text_color(pal.text)
                                            .whitespace_normal()
                                            .child("Обычно проверка не мешает: хэш считается на лету при скачивании и почти не нагружает компьютер. Выключить стоит, если контрольная сумма в метаданных Яндекса устарела или неверна — тогда без проверки файл сохранится как есть; ещё — на очень слабом ПК ради экономии процессора.")
                                            .into_any_element()
                                    } else {
                                        div().into_any_element()
                                    }),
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
                                    .text_color(pal.muted)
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
                                            .id("settings-dir-wrap")
                                            .flex_1()
                                            .min_w_0()
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|_, _: &MouseDownEvent, _w, cx| {
                                                    cx.stop_propagation()
                                                }),
                                            )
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

                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.muted)
                                    .child("Обновления"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        Button::new("settings-check-updates")
                                            .label(if self.update_checking {
                                                "Проверяю…"
                                            } else {
                                                "Проверить обновления"
                                            })
                                            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                                this.spawn_update_check();
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .text_xs()
                                            .text_color(match &self.update_result {
                                                Some(Ok(u)) if u.has_update => pal.accent,
                                                Some(Err(_)) => pal.err,
                                                _ => pal.muted,
                                            })
                                            .child(self.update_summary()),
                                    ),
                            )
                            .child(if let Some(url) = self
                                .update_result
                                .as_ref()
                                .and_then(|r| r.as_ref().ok())
                                .filter(|u| u.has_update)
                                .map(|u| u.url.clone())
                            {
                                let u_open = url.clone();
                                div()
                                    .id("settings-release-link")
                                    .cursor_pointer()
                                    .text_xs()
                                    .text_color(pal.accent)
                                    .child(format!("Открыть страницу релиза: {url}"))
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                                        this.open_url(u_open.clone(), cx);
                                    }))
                                    .into_any_element()
                            } else {
                                div().into_any_element()
                            })
                            .child(
                                Checkbox::new("settings-updates-on-start")
                                    .checked(self.updates_on_start)
                                    .label("Проверять обновления при запуске (не чаще раза в сутки)")
                                    .on_click(cx.listener(|this, checked: &bool, _w, cx| {
                                        this.on_toggle_updates(*checked, cx)
                                    })),
                            ),
                    )
                    .child(account_section),
            )
            .into_any_element()
    }
}

impl Render for Root {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = palette(Theme::global(cx).mode.is_dark());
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
            .flex()
            .flex_col()
            .bg(pal.window)
            .text_color(pal.text)
            .text_sm()
            .child(self.render_header(cx));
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
        if self.confirm_delete.is_some() {
            root = root.child(self.render_confirm(cx));
        }
        if self.upload_open {
            root = root.child(self.render_upload(cx));
        }
        // Перетаскивание файлов/папок из проводника в окно: gpui отдаёт пути
        // в ExternalPaths, открываем окно выгрузки с уже добавленными путями.
        root = root.on_drop(move |paths: &ExternalPaths, _window: &mut Window, cx: &mut App| {
            let ps: Vec<PathBuf> = paths.paths().to_vec();
            if ps.is_empty() {
                return;
            }
            drop_entity.update(cx, |this, cx| {
                this.open_upload(Some(ps), cx);
                this.push_log("Перетащено в окно — выберите папку на Диске и нажмите «Выгрузить»");
                cx.notify();
            });
        });
        root
    }
}

/// Иконка приложения для окна (PNG встроен в бинарь).
fn app_icon() -> Option<Arc<image::RgbaImage>> {
    let bytes = include_bytes!("../../../assets/icon.png");
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    Some(Arc::new(img))
}

/// Иконка для логотипа в шапке окна (gpui::Image из тех же байтов PNG).
fn icon_image() -> Arc<Image> {
    static ICON: std::sync::OnceLock<Arc<Image>> = std::sync::OnceLock::new();
    ICON.get_or_init(|| {
        Arc::new(Image::from_bytes(
            ImageFormat::Png,
            include_bytes!("../../../assets/logo.png").to_vec(),
        ))
    })
    .clone()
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
    // Воркеров — по числу ядер (4..=8): на них идут до 16 параллельных
    // загрузок и потоковое хэширование; блокирующие записи redb вынесены в
    // blocking-пул (spawn_blocking), поэтому воркеры им не заняты.
    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(4, 8);
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(workers)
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
            apply_theme(cx, false);
            let options = WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some("Yadirust".into()),
                    ..Default::default()
                }),
                // Иконка окна/панели задач из assets/icon.png (та же, что в .exe).
                icon: app_icon(),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(|cx| Root::new(svc.clone(), rt_handle.clone(), window, cx))
            })
            .detach_and_log_err(cx);
        });
}
