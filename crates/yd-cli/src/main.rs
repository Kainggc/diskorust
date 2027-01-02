//! `diskorust-cli` (бывший `yd`) — тонкий CLI над контрольным API запущенного приложения (`diskorust.exe`).
//!
//! Все команды идут через `ControlClient` (loopback + Bearer из `control.json`).
//! Если GUI закрыт — понятная ошибка «приложение не запущено».

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use std::path::PathBuf;
use yd_core::ByteFormat;
use yd_core::{AppPaths, TaskStatus, ThemePreference};
use yd_service::{
    ControlClient, CreateDownloadRequest, CreateUploadRequest, DEFAULT_TASK_FILES_LIMIT,
    SettingsPatch,
};

#[derive(Parser, Debug)]
#[command(
    name = "diskorust-cli",
    version,
    about = "CLI для Diskorust (через запущенное приложение)"
)]
struct Args {
    /// Путь к control.json (по умолчанию — в папке данных приложения;
    /// переопределяется DISKORUST_DATA_DIR).
    #[arg(long, global = true)]
    control_file: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand, Debug)]
// Одноразовый CLI: большой вариант `Settings` не мешает (память не критична).
#[allow(clippy::large_enum_variant)]
enum Cmd {
    /// Статус приложения, подключения и движка.
    Status,
    /// Список задач.
    List,
    /// Подробности задачи (файлы внутри).
    Task {
        task_id: String,
        /// Только проблемные файлы (ошибки/пропущенные).
        #[arg(long)]
        failed: bool,
        /// Показать окно файлов: смещение (по умолчанию 0).
        #[arg(long)]
        offset: Option<u32>,
        /// Показать окно файлов: сколько файлов (по умолчанию 100; 0 — все файлы).
        #[arg(long)]
        limit: Option<u32>,
    },
    /// Скачать публичную ссылку.
    Download {
        url: String,
        /// Папка назначения (по умолчанию — папка по умолчанию из настроек).
        #[arg(long)]
        dest: Option<PathBuf>,
        #[arg(long)]
        concurrency: Option<usize>,
        /// Не проверять хэши после скачивания.
        #[arg(long)]
        no_verify: bool,
    },
    /// Переименовать задачу (пустое название — вернуть название по умолчанию).
    Rename {
        task_id: String,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        title: Vec<String>,
    },
    /// Пауза задачи.
    Pause { task_id: String },
    /// Продолжить задачу.
    Resume { task_id: String },
    /// Показать очередь: лимит, активные и ожидающие задачи.
    Queue,
    /// Запустить ожидающую задачу сейчас (можно указать, какую активную приостановить).
    StartNow {
        task_id: String,
        /// id активной задачи, которую приостановить (по умолчанию — последнюю запущенную).
        #[arg(long)]
        preempt: Option<String>,
    },
    /// Перенести ожидающую задачу в начало очереди.
    Promote { task_id: String },
    /// Пауза всех активных и ожидающих задач.
    PauseAll,
    /// Продолжить все задачи на паузе.
    ResumeAll,
    /// Пересчитать хэши файлов задачи (verify-only, без сети).
    Verify { task_id: String },
    /// Проверить публичную ссылку задачи на новые файлы и докачать их.
    Rescan { task_id: String },
    /// Включить/выключить автопроверку новых файлов по таймеру.
    AutoRescan {
        task_id: String,
        /// on или off.
        #[arg(value_parser = ["on", "off"])]
        state: String,
        /// Интервал в минутах (1..=1440; по умолчанию оставить текущий).
        #[arg(long)]
        interval: Option<u32>,
    },
    /// Не скачивать файлы с указанными номерами (индексы из `diskorust-cli task`).
    Skip {
        task_id: String,
        #[arg(required = true)]
        indices: Vec<u32>,
    },
    /// Снова скачивать файлы с указанными номерами (для паузной/завершённой задачи).
    Unskip {
        task_id: String,
        #[arg(required = true)]
        indices: Vec<u32>,
    },
    /// Удалить задачу из списка (скачанные файлы остаются, недокачанные .part удаляются).
    Remove { task_id: String },
    /// Показать или изменить настройки.
    Settings {
        /// Новая папка скачивания по умолчанию.
        #[arg(long)]
        default_dest: Option<PathBuf>,
        /// Число одновременных загрузок (1..=128).
        #[arg(long)]
        concurrency: Option<usize>,
        /// Максимум одновременно активных задач (1..=8; по умолчанию 2).
        #[arg(long)]
        max_active_tasks: Option<usize>,
        /// Единицы общего счётчика: gb или mb.
        #[arg(long, value_parser = ["gb", "mb"])]
        total_format: Option<String>,
        /// Единицы размеров файлов: gb или mb.
        #[arg(long, value_parser = ["gb", "mb"])]
        files_format: Option<String>,
        /// Тема оформления: light, mint, dark или neon.
        #[arg(long, value_parser = ["light", "mint", "dark", "neon"])]
        theme: Option<String>,
        /// Перезаписывать существующие файлы при выгрузке по умолчанию: on или off.
        #[arg(long, value_parser = ["on", "off"])]
        overwrite_uploads: Option<String>,
        /// Показывать зону drag-n-drop в левой панели: on или off.
        #[arg(long, value_parser = ["on", "off"])]
        drop_zone: Option<String>,
        /// ClientID приложения Яндекс OAuth (для входа по коду).
        #[arg(long)]
        oauth_client_id: Option<String>,
        /// Client secret приложения Яндекс OAuth читается из стандартного
        /// ввода (не из аргументов — чтобы не попасть в список процессов и
        /// историю команд); пустая строка очищает секрет.
        #[arg(long)]
        oauth_client_secret_stdin: bool,
        /// Удалить сохранённый Client secret приложения OAuth.
        #[arg(long)]
        clear_oauth_client_secret: bool,
        /// API-ключ Google Диска читается из стандартного ввода (не из
        /// аргументов); пустая строка очищает ключ.
        #[arg(long)]
        google_api_key_stdin: bool,
        /// Удалить сохранённый API-ключ Google Диска.
        #[arg(long)]
        clear_google_api_key: bool,
        /// Проверять обновления при запуске: on или off.
        #[arg(long, value_parser = ["on", "off"])]
        check_updates: Option<String>,
        /// Гео проверки подключения через сторонний ipwho.is (IP уходит ему): on или off.
        #[arg(long, value_parser = ["on", "off"])]
        netcheck_geo: Option<String>,
        /// Включить MCP-сервер: on или off.
        #[arg(long, value_parser = ["on", "off"])]
        mcp_enabled: Option<String>,
        /// Разрешить MCP изменяющие инструменты (режим --allow-write): on или off.
        #[arg(long, value_parser = ["on", "off"])]
        mcp_allow_write: Option<String>,
        /// Папка, разрешённая MCP (полный список; можно несколько раз).
        #[arg(long = "mcp-allow-path", value_name = "DIR")]
        mcp_allow_paths: Vec<PathBuf>,
        /// Очистить список разрешённых MCP папок.
        #[arg(long)]
        clear_mcp_paths: bool,
        /// Разрешить MCP любые локальные папки: on или off.
        #[arg(long, value_parser = ["on", "off"])]
        mcp_allow_all_paths: Option<String>,
        /// Звук при завершении задачи или ошибке (оба сразу): on или off.
        #[arg(long, value_parser = ["on", "off"])]
        notify_sound: Option<String>,
        /// Звук при успешном завершении задачи: on или off.
        #[arg(long, value_parser = ["on", "off"])]
        notify_sound_complete: Option<String>,
        /// Звук при ошибке задачи: on или off.
        #[arg(long, value_parser = ["on", "off"])]
        notify_sound_error: Option<String>,
        /// Общий лимит скорости, Мбит/с (0 — без ограничения).
        #[arg(long)]
        speed_limit_mbps: Option<f64>,
        /// Свой файл звука для завершения задачи (WAV, MP3, OGG, FLAC, M4A или AAC; абсолютный путь).
        #[arg(long, value_name = "FILE")]
        notify_sound_file_complete: Option<PathBuf>,
        /// Вернуть системный звук завершения (очистить свой файл).
        #[arg(long)]
        clear_notify_sound_file_complete: bool,
        /// Свой файл звука для ошибки задачи (WAV, MP3, OGG, FLAC, M4A или AAC; абсолютный путь).
        #[arg(long, value_name = "FILE")]
        notify_sound_file_error: Option<PathBuf>,
        /// Вернуть системный звук ошибки (очистить свой файл).
        #[arg(long)]
        clear_notify_sound_file_error: bool,
        /// Режим конфиденциальности для скриншотов: on или off.
        #[arg(long, value_parser = ["on", "off"])]
        privacy_mode: Option<String>,
    },
    /// Подключение к Яндекс.Диску: из какой страны и через какой IP виден трафик (VPN или напрямую).
    Connection,
    /// Аккаунт Яндекс.Диска: подключён ли, логин, занято/всего.
    Account,
    /// Проверить обновления программы на GitHub.
    UpdateCheck,
    /// Подключить аккаунт: без аргументов — вход по коду на странице Яндекса;
    /// `--token-stdin` — прочитать OAuth-токен из стандартного ввода.
    Login {
        /// Прочитать OAuth-токен из stdin (не из аргументов — чтобы токен не
        /// попал в список процессов и историю команд); пустая строка — ошибка.
        #[arg(long)]
        token_stdin: bool,
    },
    /// Отключить аккаунт (удалить сохранённый токен).
    Logout,
    /// Содержимое папки на своём Диске.
    Remote {
        /// Путь на своём Диске (по умолчанию «/»).
        #[arg(default_value = "/")]
        path: String,
        #[arg(long, default_value_t = 100)]
        limit: u32,
        #[arg(long, default_value_t = 0)]
        offset: u32,
    },
    /// Получить публичную ссылку на выгруженную задачу.
    Publish { task_id: String },
    /// Закрыть публичный доступ к выгруженной задаче.
    Unpublish { task_id: String },
    /// Выгрузить локальные файлы/папки на свой Диск (нужен OAuth-токен).
    Upload {
        #[arg(required = true)]
        paths: Vec<PathBuf>,
        /// Папка на Диске (по умолчанию «/»).
        #[arg(long, default_value = "/")]
        dest: String,
        /// Перезаписывать существующие файлы на Диске.
        #[arg(long)]
        overwrite: bool,
    },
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

fn human_status(s: TaskStatus, upload: bool) -> &'static str {
    match s {
        TaskStatus::Queued => "в очереди",
        TaskStatus::Scanning => {
            if upload {
                "обход папок"
            } else {
                "обход ссылки"
            }
        }
        TaskStatus::Running => {
            if upload {
                "выгружается"
            } else {
                "качается"
            }
        }
        TaskStatus::Paused => "пауза",
        TaskStatus::Verifying => "проверка",
        TaskStatus::Completed => "готово",
        TaskStatus::Failed => "ошибка",
        TaskStatus::Canceled => "отменена",
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    let control_json = args
        .control_file
        .unwrap_or_else(|| AppPaths::resolve().control_json());
    let client = ControlClient::discover(&control_json).with_context(|| {
        let app_bin = if cfg!(windows) {
            "diskorust.exe"
        } else {
            "Diskorust"
        };
        format!(
            "не удалось подключиться к приложению (control.json: {}). Запущен ли {app_bin}?",
            control_json.display()
        )
    })?;

    match args.cmd {
        Cmd::Status => {
            let st = client.status().await?;
            println!("Diskorust {} (API v{})", st.app_version, st.api_version);
            println!(
                "PID: {}   одновременных загрузок: {}   активных задач: {}",
                st.pid, st.concurrency, st.active_tasks
            );
            match client.connection_info().await {
                Ok(c) => println!("{}", c.summary_ru()),
                Err(e) => println!("Подключение к ЯД: не удалось определить ({e})"),
            }
        }
        Cmd::UpdateCheck => {
            let u = client.check_updates().await?;
            println!("Текущая версия: {}", u.current);
            println!("Последний релиз на GitHub: {}", u.latest);
            if u.has_update {
                println!("Доступно обновление: {} — {}", u.latest, u.url);
                let notes = u.notes.trim();
                if !notes.is_empty() {
                    println!("{}", notes);
                }
            } else {
                println!("У вас последняя версия.");
            }
        }
        Cmd::List => {
            let tasks = client.list_tasks().await?;
            if tasks.is_empty() {
                println!("Задач нет.");
            }
            for t in tasks {
                println!(
                    "{}  [{}]  {}  {}/{} файлов, {} / {}  → {}  {}",
                    t.id,
                    human_status(t.status, t.kind == yd_core::TaskKind::Upload),
                    t.title.as_deref().unwrap_or("(без названия)"),
                    t.done_files,
                    t.total_files,
                    human_bytes(t.done_bytes),
                    human_bytes(t.total_bytes),
                    t.dest_dir.display(),
                    t.error
                        .as_deref()
                        .map(|e| format!("| {e}"))
                        .unwrap_or_default(),
                );
            }
        }
        Cmd::Task {
            task_id,
            failed,
            offset,
            limit,
        } => {
            // Всегда окно файлов (по умолчанию 100): у 100-тысячной задачи
            // весь список — мегабайты JSON. `--limit 0` — явно все файлы.
            let d = client
                .get_task_page(
                    &task_id,
                    failed,
                    offset.unwrap_or(0),
                    limit.unwrap_or(DEFAULT_TASK_FILES_LIMIT),
                )
                .await?;
            let t = &d.task;
            println!(
                "Задача {}  [{}]  {}/{} файлов, {} / {}",
                t.id,
                human_status(t.status, t.kind == yd_core::TaskKind::Upload),
                t.done_files,
                t.total_files,
                human_bytes(t.done_bytes),
                human_bytes(t.total_bytes)
            );
            println!("Папка: {}", t.dest_dir.display());
            if let Some(e) = &t.error {
                println!("Ошибка: {e}");
            }
            let mut n = 0;
            for f in &d.files {
                let is_bad = matches!(
                    f.status,
                    yd_core::FileStatus::Failed | yd_core::FileStatus::Skipped
                );
                if failed && !is_bad {
                    continue;
                }
                n += 1;
                println!(
                    "  [{}] {} ({} / {}){}",
                    format!("{:?}", f.status).to_lowercase(),
                    f.local_rel.display(),
                    human_bytes(f.bytes_done),
                    human_bytes(f.size),
                    f.error
                        .as_deref()
                        .map(|e| format!(" — {e}"))
                        .unwrap_or_default()
                );
            }
            if n == 0 && failed {
                println!("Проблемных файлов нет.");
            }
            if d.limit > 0 && d.total as usize > d.files.len() + d.offset as usize {
                println!(
                    "Показаны файлы {}–{} из {} (--offset {} --limit {})",
                    d.offset + 1,
                    d.offset + d.files.len() as u32,
                    d.total,
                    d.offset + d.files.len() as u32,
                    d.limit
                );
            }
        }
        Cmd::Download {
            url,
            dest,
            concurrency,
            no_verify,
        } => {
            let accepted = client
                .add_download(&CreateDownloadRequest {
                    url,
                    dest_dir: dest,
                    concurrency,
                    verify: if no_verify { Some(false) } else { None },
                })
                .await?;
            println!("{}", accepted.task_id);
        }
        Cmd::Rename { task_id, title } => {
            let joined = title.join(" ");
            let title = if joined.trim().is_empty() {
                None
            } else {
                Some(joined)
            };
            let d = client.rename_task(&task_id, title).await?;
            match d.task.title.as_deref() {
                Some(t) => println!("Название задачи: {t}"),
                None => println!("Название задачи сброшено (по умолчанию)."),
            }
        }
        Cmd::Pause { task_id } => {
            client.pause_task(&task_id).await?;
            println!("Пауза: {task_id}");
        }
        Cmd::Resume { task_id } => {
            client.resume_task(&task_id).await?;
            println!("Продолжено: {task_id}");
        }
        Cmd::Queue => {
            let q = client.queue().await?;
            let tasks = client.list_tasks().await.unwrap_or_default();
            let title_of = |id: &str| {
                tasks
                    .iter()
                    .find(|t| t.id == id)
                    .map(|t| {
                        let name = t
                            .title
                            .clone()
                            .unwrap_or_else(|| format!("Задача {}", &t.id[..t.id.len().min(8)]));
                        format!("{name} [{id}]")
                    })
                    .unwrap_or_else(|| id.to_string())
            };
            println!(
                "Одновременно активных: {} (лимит {})",
                q.active.len(),
                q.limit
            );
            if q.active.is_empty() {
                println!("Активных задач нет.");
            } else {
                println!("Активные:");
                for (i, id) in q.active.iter().enumerate() {
                    println!("  {}. {}", i + 1, title_of(id));
                }
            }
            if q.waiting.is_empty() {
                println!("Очередь пуста.");
            } else {
                println!("В очереди:");
                for (i, id) in q.waiting.iter().enumerate() {
                    println!("  {}. {}", i + 1, title_of(id));
                }
            }
        }
        Cmd::StartNow { task_id, preempt } => {
            let r = client.start_now_task(&task_id, preempt.clone()).await?;
            match r.preempted_task_id {
                Some(p) => println!("Запущено сейчас: {task_id} (приостановлена: {p})"),
                None => println!("Запущено сейчас: {task_id}"),
            }
        }
        Cmd::Promote { task_id } => {
            client.promote_task(&task_id).await?;
            println!("Перенесено в начало очереди: {task_id}");
        }
        Cmd::PauseAll => {
            let r = client.pause_all().await?;
            println!("Поставлено на паузу задач: {}", r.affected);
        }
        Cmd::ResumeAll => {
            let r = client.resume_all().await?;
            println!("Продолжено задач: {}", r.affected);
        }
        Cmd::Verify { task_id } => {
            client.verify_task(&task_id).await?;
            println!("Проверка запущена: {task_id}");
        }
        Cmd::Rescan { task_id } => {
            let r = client.rescan_task(&task_id).await?;
            if r.added_files == 0 {
                println!(
                    "Проверка новых файлов: новых файлов нет (всего в задаче: {}).",
                    r.total_files
                );
            } else {
                println!(
                    "Проверка новых файлов: добавлено {} (всего в задаче: {}), скачивание запущено.",
                    r.added_files, r.total_files
                );
            }
        }
        Cmd::AutoRescan {
            task_id,
            state,
            interval,
        } => {
            let t = client
                .set_auto_rescan(&task_id, state == "on", interval)
                .await?;
            if t.auto_rescan_enabled {
                println!(
                    "Автопроверка новых файлов включена: каждые {} мин (задача {task_id}).",
                    t.auto_rescan_interval_minutes
                );
            } else {
                println!("Автопроверка новых файлов выключена (задача {task_id}).");
            }
            if let Some(next) = t.auto_rescan_next_at {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs() as i64)
                    .unwrap_or(0);
                println!(
                    "Следующая проверка: через ~{} мин.",
                    ((next - now).max(0) + 59) / 60
                );
            }
        }
        Cmd::Skip { task_id, indices } => {
            client.set_files_skipped(&task_id, &indices, true).await?;
            println!("Помечены «не скачивать»: {indices:?}");
        }
        Cmd::Unskip { task_id, indices } => {
            client.set_files_skipped(&task_id, &indices, false).await?;
            println!("Снова скачивать: {indices:?}");
        }
        Cmd::Remove { task_id } => {
            client.remove_task(&task_id).await?;
            println!(
                "Удалено из списка: {task_id} (скачанные файлы остались, недокачанные части удалены)"
            );
        }
        Cmd::Settings {
            default_dest,
            concurrency,
            max_active_tasks,
            total_format,
            files_format,
            theme,
            overwrite_uploads,
            drop_zone,
            oauth_client_id,
            oauth_client_secret_stdin,
            clear_oauth_client_secret,
            google_api_key_stdin,
            clear_google_api_key,
            check_updates,
            netcheck_geo,
            mcp_enabled,
            mcp_allow_write,
            mcp_allow_paths,
            clear_mcp_paths,
            mcp_allow_all_paths,
            notify_sound,
            notify_sound_complete,
            notify_sound_error,
            notify_sound_file_complete,
            clear_notify_sound_file_complete,
            notify_sound_file_error,
            clear_notify_sound_file_error,
            privacy_mode,
            speed_limit_mbps,
        } => {
            if default_dest.is_none()
                && concurrency.is_none()
                && max_active_tasks.is_none()
                && total_format.is_none()
                && files_format.is_none()
                && theme.is_none()
                && overwrite_uploads.is_none()
                && drop_zone.is_none()
                && oauth_client_id.is_none()
                && !oauth_client_secret_stdin
                && !clear_oauth_client_secret
                && !google_api_key_stdin
                && !clear_google_api_key
                && check_updates.is_none()
                && netcheck_geo.is_none()
                && mcp_enabled.is_none()
                && mcp_allow_write.is_none()
                && mcp_allow_paths.is_empty()
                && !clear_mcp_paths
                && mcp_allow_all_paths.is_none()
                && notify_sound.is_none()
                && notify_sound_complete.is_none()
                && notify_sound_error.is_none()
                && speed_limit_mbps.is_none()
                && notify_sound_file_complete.is_none()
                && !clear_notify_sound_file_complete
                && notify_sound_file_error.is_none()
                && !clear_notify_sound_file_error
                && privacy_mode.is_none()
            {
                let s = client.get_settings().await?;
                println!("одновременных загрузок: {}", s.settings.concurrency);
                println!(
                    "одновременно активных задач: {} (допустимо 1–8)",
                    s.settings.max_active_tasks
                );
                println!(
                    "проверять хэши: {}",
                    if s.settings.verify_after_download {
                        "да"
                    } else {
                        "нет"
                    }
                );
                println!(
                    "оставлять .part при отмене: {}",
                    if s.settings.keep_part_on_cancel {
                        "да"
                    } else {
                        "нет"
                    }
                );
                println!(
                    "сохранять корневую папку: {}",
                    if s.settings.preserve_root_folder {
                        "да"
                    } else {
                        "нет"
                    }
                );
                println!(
                    "перезаписывать при выгрузке: {}",
                    if s.settings.overwrite_uploads {
                        "да"
                    } else {
                        "нет"
                    }
                );
                println!(
                    "зона drag-n-drop в левой панели: {}",
                    if s.settings.show_drop_zone {
                        "показывать"
                    } else {
                        "скрыта"
                    }
                );
                println!("папка по умолчанию: {}", s.default_dest_dir.display());
                println!(
                    "единицы общего счётчика: {}",
                    s.settings.total_format.label()
                );
                println!(
                    "единицы размеров файлов: {}",
                    s.settings.files_format.label()
                );
                println!("тема оформления: {}", s.settings.theme.label());
                println!(
                    "OAuth ClientID для входа по коду: {}",
                    if s.settings.oauth_client_id.is_some() {
                        "задан"
                    } else {
                        "не задан"
                    }
                );
                println!(
                    "OAuth секрет: {}",
                    if s.oauth_client_secret_set {
                        "задан"
                    } else {
                        "не задан"
                    }
                );
                println!(
                    "API-ключ Google Диска: {}",
                    if s.google_api_key_set {
                        "задан"
                    } else {
                        "не задан"
                    }
                );
                println!(
                    "проверять обновления при запуске: {}",
                    if s.settings.check_updates_on_start {
                        "да"
                    } else {
                        "нет"
                    }
                );
                println!(
                    "гео проверки подключения (ipwho.is): {}",
                    if s.settings.netcheck_external_geo {
                        "да (IP отправляется стороннему сервису)"
                    } else {
                        "нет"
                    }
                );
                println!(
                    "MCP-сервер: {} ({})",
                    if s.settings.mcp_enabled {
                        "включён"
                    } else {
                        "выключен"
                    },
                    if s.settings.mcp_allow_write {
                        "чтение и запись"
                    } else {
                        "только чтение"
                    }
                );
                println!(
                    "MCP: любые папки: {}",
                    if s.settings.mcp_allow_all_paths {
                        "да"
                    } else {
                        "нет"
                    }
                );
                if s.settings.mcp_allowed_paths.is_empty() {
                    println!("разрешённые папки MCP: (нет, только папка загрузок)");
                } else {
                    for p in &s.settings.mcp_allowed_paths {
                        println!("разрешённая папка MCP: {}", p.display());
                    }
                }
                println!(
                    "звук при завершении задачи: {}   при ошибке: {}",
                    if s.settings.notify_sound_complete {
                        "да"
                    } else {
                        "нет"
                    },
                    if s.settings.notify_sound_error {
                        "да"
                    } else {
                        "нет"
                    }
                );
                println!(
                    "лимит скорости: {}",
                    yd_core::settings::speed_limit_label(s.settings.speed_limit_kbps)
                );
                match &s.settings.notify_sound_file_complete {
                    Some(p) => println!("свой звук завершения: {}", p.display()),
                    None => println!("свой звук завершения: системный"),
                }
                match &s.settings.notify_sound_file_error {
                    Some(p) => println!("свой звук ошибки: {}", p.display()),
                    None => println!("свой звук ошибки: системный"),
                }
            } else {
                let speed_limit_kbps = match speed_limit_mbps {
                    None => None,
                    Some(v) if !v.is_finite() || v < 0.0 || v > 10_000.0 => {
                        anyhow::bail!("лимит скорости: нужно число Мбит/с от 0 до 10 000")
                    }
                    Some(v) => Some((v * 1000.0).round() as u32),
                };
                let parse_fmt = |v: &Option<String>| -> Result<Option<ByteFormat>, String> {
                    match v.as_deref() {
                        None => Ok(None),
                        Some("gb") => Ok(Some(ByteFormat::Gb)),
                        Some("mb") => Ok(Some(ByteFormat::Mb)),
                        Some(other) => Err(format!("формат {other}: нужно gb или mb")),
                    }
                };
                let total_format = parse_fmt(&total_format).map_err(|e| anyhow::anyhow!(e))?;
                let files_format = parse_fmt(&files_format).map_err(|e| anyhow::anyhow!(e))?;
                let theme = match theme.as_deref() {
                    None => None,
                    Some("light") => Some(ThemePreference::Light),
                    Some("mint") => Some(ThemePreference::Mint),
                    Some("dark") => Some(ThemePreference::Dark),
                    Some("neon") => Some(ThemePreference::Neon),
                    Some(other) => anyhow::bail!("тема {other}: нужно light, mint, dark или neon"),
                };
                if oauth_client_secret_stdin && clear_oauth_client_secret {
                    anyhow::bail!(
                        "--oauth-client-secret-stdin и --clear-oauth-client-secret нельзя вместе"
                    );
                }
                if google_api_key_stdin && clear_google_api_key {
                    anyhow::bail!("--google-api-key-stdin и --clear-google-api-key нельзя вместе");
                }
                let google_api_key: Option<String> = if clear_google_api_key {
                    Some(String::new())
                } else if google_api_key_stdin {
                    use std::io::BufRead as _;
                    let mut line = String::new();
                    std::io::stdin()
                        .lock()
                        .read_line(&mut line)
                        .map_err(|e| anyhow::anyhow!("чтение API-ключа Google из stdin: {e}"))?;
                    Some(line.trim().to_string())
                } else {
                    None
                };
                let oauth_client_secret: Option<String> = if clear_oauth_client_secret {
                    Some(String::new())
                } else if oauth_client_secret_stdin {
                    use std::io::BufRead as _;
                    let mut line = String::new();
                    std::io::stdin()
                        .lock()
                        .read_line(&mut line)
                        .map_err(|e| anyhow::anyhow!("чтение Client secret из stdin: {e}"))?;
                    Some(line.trim().to_string())
                } else {
                    None
                };
                if clear_mcp_paths && !mcp_allow_paths.is_empty() {
                    anyhow::bail!("--clear-mcp-paths и --mcp-allow-path нельзя вместе");
                }
                if notify_sound_file_complete.is_some() && clear_notify_sound_file_complete {
                    anyhow::bail!(
                        "--notify-sound-file-complete и --clear-notify-sound-file-complete нельзя вместе"
                    );
                }
                if notify_sound_file_error.is_some() && clear_notify_sound_file_error {
                    anyhow::bail!(
                        "--notify-sound-file-error и --clear-notify-sound-file-error нельзя вместе"
                    );
                }
                let notify_sound_file_complete_patch = if clear_notify_sound_file_complete {
                    Some(PathBuf::new())
                } else {
                    notify_sound_file_complete
                };
                let notify_sound_file_error_patch = if clear_notify_sound_file_error {
                    Some(PathBuf::new())
                } else {
                    notify_sound_file_error
                };
                let mcp_allowed_paths = if clear_mcp_paths {
                    Some(Vec::new())
                } else if !mcp_allow_paths.is_empty() {
                    Some(mcp_allow_paths)
                } else {
                    None
                };
                let s = client
                    .patch_settings(&SettingsPatch {
                        default_dest_dir: default_dest,
                        concurrency,
                        max_active_tasks,
                        total_format,
                        files_format,
                        theme,
                        overwrite_uploads: overwrite_uploads.as_deref().map(|v| v == "on"),
                        show_drop_zone: drop_zone.as_deref().map(|v| v == "on"),
                        oauth_client_id,
                        oauth_client_secret,
                        google_api_key,
                        check_updates_on_start: check_updates.as_deref().map(|v| v == "on"),
                        netcheck_external_geo: netcheck_geo.as_deref().map(|v| v == "on"),
                        mcp_enabled: mcp_enabled.as_deref().map(|v| v == "on"),
                        mcp_allow_write: mcp_allow_write.as_deref().map(|v| v == "on"),
                        mcp_allowed_paths,
                        mcp_allow_all_paths: mcp_allow_all_paths.as_deref().map(|v| v == "on"),
                        notify_sound: notify_sound.as_deref().map(|v| v == "on"),
                        notify_sound_complete: notify_sound_complete.as_deref().map(|v| v == "on"),
                        notify_sound_error: notify_sound_error.as_deref().map(|v| v == "on"),
                        notify_sound_file_complete: notify_sound_file_complete_patch,
                        notify_sound_file_error: notify_sound_file_error_patch,
                        privacy_mode: privacy_mode.as_deref().map(|v| v == "on"),
                        speed_limit_kbps,
                        ..Default::default()
                    })
                    .await?;
                println!(
                    "Сохранено. Папка по умолчанию: {}   загрузок: {}   счётчик: {}   файлы: {}",
                    s.default_dest_dir.display(),
                    s.settings.concurrency,
                    s.settings.total_format.label(),
                    s.settings.files_format.label()
                );
            }
        }
        Cmd::Connection => match client.connection_info().await {
            Ok(c) => {
                println!("{}", c.summary_ru());
                println!("IP: {}", c.ip);
                if c.geo_skipped {
                    println!(
                        "Гео: отключено (IP не отправляется сторонним сервисам; включить — `settings --netcheck-geo on`)"
                    );
                }
                if !c.country_code.is_empty() {
                    println!("Страна: {}", c.country_code);
                }
                if let Some(city) = &c.city {
                    println!("Город: {city}");
                }
                if let Some(org) = &c.org {
                    println!("Провайдер: {org}");
                }
            }
            Err(e) => println!("Не удалось определить подключение: {e}"),
        },
        Cmd::Account => {
            let acc = client.account().await?;
            if let Some(info) = acc.account {
                let login = info
                    .user
                    .as_ref()
                    .and_then(|u| u.login.clone().or_else(|| u.display_name.clone()))
                    .unwrap_or_else(|| "аккаунт".into());
                let free = info.total_space.saturating_sub(info.used_space);
                println!("Аккаунт: {login}");
                println!(
                    "Занято: {} из {} (свободно {})",
                    human_bytes(info.used_space),
                    human_bytes(info.total_space),
                    human_bytes(free)
                );
            } else if let Some(err) = &acc.error {
                if acc.auth_error {
                    println!("Токен отклонён Яндексом: {err}");
                    println!(
                        "Подключить заново: diskorust-cli login (вход по коду) или diskorust-cli login --token-stdin"
                    );
                } else {
                    println!("Не удалось проверить аккаунт: {err}");
                    println!("Токен сохранён — попробуйте позже.");
                }
            } else {
                println!(
                    "Аккаунт не подключён. Подключить: diskorust-cli login (вход по коду) или diskorust-cli login --token-stdin"
                );
            }
        }
        Cmd::Login { token_stdin } => {
            if token_stdin {
                use std::io::Read;
                let mut token = String::new();
                std::io::stdin().read_to_string(&mut token)?;
                let token = token.trim();
                if token.is_empty() {
                    eprintln!("Ошибка: пустой токен в stdin.");
                    std::process::exit(1);
                }
                match client.set_token(token).await {
                    Ok(acc) => {
                        let login = acc
                            .account
                            .as_ref()
                            .and_then(|i| i.user.as_ref())
                            .and_then(|u| u.login.clone().or_else(|| u.display_name.clone()))
                            .unwrap_or_else(|| "аккаунт".into());
                        println!("Аккаунт подключён: {login}");
                    }
                    Err(e) => {
                        eprintln!("Токен не принят: {e}");
                        std::process::exit(1);
                    }
                }
            } else {
                // Вход по коду (device flow): показываем код и ждём подтверждения.
                let st = client.device_start().await?;
                println!(
                    "Откройте {} и введите код: {}",
                    st.verification_url
                        .as_deref()
                        .unwrap_or("https://oauth.yandex.ru/device"),
                    st.user_code.as_deref().unwrap_or("—")
                );
                if let Some(m) = &st.message {
                    println!("{m}");
                }
                let t0 = std::time::Instant::now();
                loop {
                    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                    let s = client.device_status().await?;
                    match s.state.as_str() {
                        "done" => {
                            println!(
                                "{}",
                                s.message.unwrap_or_else(|| "Аккаунт подключён.".into())
                            );
                            break;
                        }
                        "error" => {
                            eprintln!(
                                "Ошибка: {}",
                                s.message.unwrap_or_else(|| "вход не удался".into())
                            );
                            std::process::exit(1);
                        }
                        _ => {
                            if t0.elapsed().as_secs() > 330 {
                                eprintln!("Ошибка: код устарел, попробуйте ещё раз.");
                                std::process::exit(1);
                            }
                        }
                    }
                }
            }
        }
        Cmd::Logout => {
            client.logout().await?;
            let where_from = if cfg!(target_os = "macos") {
                "из связки ключей macOS"
            } else {
                "из Windows"
            };
            println!("Аккаунт отключён, токен удалён {where_from}.");
        }
        Cmd::Remote {
            path,
            limit,
            offset,
        } => {
            let meta = client.list_remote(&path, limit, offset).await?;
            match &meta.embedded {
                Some(list) => {
                    if list.items.is_empty() {
                        println!("Папка пуста.");
                    }
                    for it in &list.items {
                        let kind = if it.is_dir() {
                            "папка"
                        } else {
                            "файл"
                        };
                        let size = it.size.map(human_bytes).unwrap_or_default();
                        println!(
                            "{kind}  {:>10}  {}",
                            size,
                            it.name.clone().unwrap_or_default()
                        );
                    }
                    println!(
                        "Всего: {} (показано {} со смещения {offset})",
                        list.total,
                        list.items.len()
                    );
                }
                None => println!("Путь: {path} (не папка)"),
            }
        }
        Cmd::Publish { task_id } => {
            let r = client.publish_task(&task_id).await?;
            for l in &r.links {
                println!("{}\t{}", l.path, l.url);
            }
        }
        Cmd::Unpublish { task_id } => {
            client.unpublish_task(&task_id).await?;
            println!("Публичный доступ закрыт: {task_id}");
        }
        Cmd::Upload {
            paths,
            dest,
            overwrite,
        } => {
            // Относительные пути превращаем в абсолютные здесь (GUI-процесс
            // работает в другой рабочей папке).
            let cwd = std::env::current_dir()?;
            let paths: Vec<PathBuf> = paths
                .into_iter()
                .map(|p| if p.is_absolute() { p } else { cwd.join(p) })
                .collect();
            let accepted = client
                .add_upload(&CreateUploadRequest {
                    paths,
                    dest_dir: dest,
                    overwrite: if overwrite { Some(true) } else { None },
                    concurrency: None,
                })
                .await?;
            println!("{}", accepted.task_id);
        }
    }
    Ok(())
}
