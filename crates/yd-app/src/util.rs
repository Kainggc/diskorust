//! Вспомогательные функции и типы GUI: форматирование, имена/подписи задач,
//! дерево файлов, иконки-константы, журнал.

use crate::prelude::*;

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub(crate) fn ellipsize_start(s: &str, max_chars: usize) -> String {
    let n = s.chars().count();
    if n <= max_chars {
        s.to_string()
    } else {
        let tail: String = s.chars().skip(n - max_chars + 1).collect();
        format!("…{tail}")
    }
}

pub(crate) fn short_id(id: &str) -> String {
    id.chars().take(8).collect()
}

pub(crate) fn human_bytes(n: u64) -> String {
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

pub(crate) fn account_login(info: &DiskInfo) -> String {
    info.user
        .as_ref()
        .and_then(|u| u.login.clone().or_else(|| u.display_name.clone()))
        .unwrap_or_else(|| "аккаунт".to_string())
}

pub(crate) fn task_status_text(s: TaskStatus, upload: bool) -> &'static str {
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

/// Короткая подпись источника задачи: ссылка без схемы.

pub(crate) fn source_short(url: &str) -> String {
    let s = url.trim();
    let s = s
        .strip_prefix("https://")
        .or_else(|| s.strip_prefix("http://"))
        .unwrap_or(s);
    s.trim_end_matches('/').to_string()
}

/// Отображаемое название задачи: переименованное или из публичной ссылки,
/// иначе «Задача 654a35b0».
pub(crate) fn task_title(t: &Task) -> String {
    match t.title.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(name) => name.to_string(),
        None => format!("Задача {}", short_id(&t.id)),
    }
}

pub(crate) fn task_url(t: &Task) -> String {
    match &t.source {
        yd_core::TaskSource::PublicLink { url, .. } => url.clone(),
        _ => String::new(),
    }
}

/// Родительская папка пути на Диске (`/backups/2026` → `/backups`, `/x` → `/`).
pub(crate) fn parent_dir(path: &str) -> String {
    match path.rfind('/') {
        Some(0) | None => "/".to_string(),
        Some(i) => path[..i].to_string(),
    }
}

/// Какое поле заполнить путём, выбранным в системном диалоге «Выбор папки».
#[derive(Clone, Copy)]
pub(crate) enum PickKind {
    /// «Папка скачивания по умолчанию» в настройках.
    SettingsDir,
    /// «Папка назначения» текущей задачи в строке добавления.
    TaskDest,
}

// ---------- Экран (Root view) ----------

/// Сглаженная скорость выбранной задачи (байт/с): считается в GUI по
/// приращению `done_bytes` между тиками обновления.
pub(crate) struct SpeedCalc {
    pub(crate) task_id: String,
    pub(crate) last_bytes: u64,
    pub(crate) at: Instant,
    pub(crate) bps: f64,
}

/// Сглаженная скорость отдельного файла (байт/с): считается в GUI по
/// приращению `bytes_done` между тиками.
pub(crate) struct FileSpeed {
    pub(crate) last_bytes: u64,
    pub(crate) at: Instant,
    pub(crate) bps: f64,
}

/// Общий первый компонент пути у показанных файлов (корневая папка публичной
/// ссылки). Если он есть у всех файлов и внутри него есть путь — возвращаем
/// его имя, чтобы не показывать корневую папку в списке файлов.
/// Строка плоского списка файлов: папка (со всеми потомками) или файл.
pub(crate) enum FileListRow {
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
pub(crate) fn build_file_rows(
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

pub(crate) fn common_root<'a>(files: &'a [yd_core::FileEntry], shown: usize) -> Option<&'a str> {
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
pub(crate) const ICON_PAUSE_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor"><rect x="5" y="4" width="5" height="16" rx="1.6"/><rect x="14" y="4" width="5" height="16" rx="1.6"/></svg>"#;
pub(crate) const ICON_PLAY_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor"><path d="M7 5.2v13.6a1.3 1.3 0 0 0 2 1.1l10.6-6.8a1.3 1.3 0 0 0 0-2.2L9 4.1A1.3 1.3 0 0 0 7 5.2z"/></svg>"#;
/// Стрелки типа задачи в списке: вниз — скачивание, вверх — выгрузка.
pub(crate) const ICON_DOWN_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor"><path d="M12 21.5 4.2 12.4h4.6V2.5h6.4v9.9h4.6L12 21.5z"/></svg>"#;
pub(crate) const ICON_UP_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor"><path d="M12 2.5l7.8 9.1h-4.6v9.9H9.2v-9.9H4.6L12 2.5z"/></svg>"#;

/// Объём для списка задач — всегда в ГБ (от 1 ГБ — один знак, меньше — два).
pub(crate) fn fmt_gb(n: u64) -> String {
    let gb = n as f64 / (1024.0 * 1024.0 * 1024.0);
    if gb >= 1.0 {
        format!("{gb:.1} ГБ")
    } else {
        format!("{gb:.2} ГБ")
    }
}

/// Запись журнала действий (внизу окна).
pub(crate) struct LogEntry {
    pub(crate) time: String,
    pub(crate) text: String,
    pub(crate) error: bool,
}
