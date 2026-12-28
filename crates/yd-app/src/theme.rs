//! Палитра приложения (светлая/тёмная темы), маппинг токенов gpui-component
//! и цвета статусов задачи/файла.

use crate::prelude::*;

/// Цвета интерфейса из утверждённого макета C: светлая — Fluent-серый +
/// индиго (#5b5ce6), тёмная — цвета варианта B (#141518 / #ffdb4d / #37b26c).
#[derive(Clone, Copy)]
pub(crate) struct Pal {
    pub(crate) window: Hsla,
    pub(crate) panel: Hsla,
    pub(crate) detail: Hsla,
    pub(crate) border: Hsla,
    pub(crate) border_soft: Hsla,
    pub(crate) text: Hsla,
    pub(crate) muted: Hsla,
    pub(crate) card: Hsla,
    pub(crate) card_border: Hsla,
    pub(crate) accent: Hsla,
    pub(crate) accent_fg: Hsla,
    pub(crate) ok: Hsla,
    pub(crate) err: Hsla,
    pub(crate) warn: Hsla,
    pub(crate) run: Hsla,
    /// Фон окна для `colors.background` в тёмной теме (в светлой фон полей
    /// белый: gpui-component красит поле ввода в `colors.background`).
    pub(crate) field_bg_light: Hsla,
    /// `colors.input`: рамка полей ввода и обычных кнопок (в тёмной теме из
    /// него же делается фон поля с прозрачностью 0.7).
    pub(crate) field_border: Hsla,
    /// Обычная кнопка (Default): фон / наведение / нажатие.
    pub(crate) button_bg: Hsla,
    pub(crate) button_hover: Hsla,
    pub(crate) button_active: Hsla,
    /// Кнопка danger (мягкая красная).
    pub(crate) danger_bg: Hsla,
    pub(crate) danger_hover: Hsla,
    pub(crate) danger_active: Hsla,
    pub(crate) danger_fg: Hsla,
}

pub(crate) fn hx(v: u32) -> Hsla {
    rgb(v).into()
}

pub(crate) fn palette(dark: bool) -> Pal {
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
pub(crate) fn override_palette(cx: &mut App, dark: bool) {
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

pub(crate) fn apply_theme(cx: &mut App, dark: bool) {
    Theme::change(
        if dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        },
        None,
        cx,
    );
    override_palette(cx, dark);
}

pub(crate) fn task_status_color(s: TaskStatus, p: Pal) -> Hsla {
    match s {
        TaskStatus::Completed => p.ok,
        TaskStatus::Failed => p.err,
        TaskStatus::Paused | TaskStatus::Canceled => p.warn,
        _ => p.run,
    }
}

pub(crate) fn file_status_text(s: FileStatus) -> &'static str {
    match s {
        FileStatus::Pending => "в очереди",
        FileStatus::Downloading => "качается",
        FileStatus::Verifying => "проверка",
        FileStatus::Done => "готово",
        FileStatus::Failed => "ошибка",
        FileStatus::Skipped => "пропущен",
        FileStatus::AlreadyExists => "уже на Диске",
        FileStatus::Paused => "пауза",
        FileStatus::Uploading => "выгрузка",
    }
}

pub(crate) fn file_status_color(s: FileStatus, p: Pal) -> Hsla {
    match s {
        FileStatus::Done => p.ok,
        FileStatus::Failed => p.err,
        FileStatus::Paused
        | FileStatus::Pending
        | FileStatus::Skipped
        | FileStatus::AlreadyExists => p.muted,
        _ => p.run,
    }
}
