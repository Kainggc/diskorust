//! Палитра приложения (четыре темы: светлая, светлая мята, тёмная, тёмная неон), маппинг
//! токенов gpui-component и цвета статусов задачи/файла.

use crate::prelude::*;

use std::sync::atomic::{AtomicU8, Ordering};

/// Активная тема для `palette()`/`active_theme()`: UI-модули рисуются вне
/// `Root` (свободные хелперы), поэтому тема хранится глобально на процесс.
static ACTIVE_THEME: AtomicU8 = AtomicU8::new(0);

fn theme_code(theme: ThemePreference) -> u8 {
    match theme {
        ThemePreference::Light => 0,
        ThemePreference::Mint => 1,
        ThemePreference::Dark => 2,
        ThemePreference::Neon => 3,
    }
}

pub(crate) fn set_active_theme(theme: ThemePreference) {
    ACTIVE_THEME.store(theme_code(theme), Ordering::Relaxed);
}

pub(crate) fn active_theme() -> ThemePreference {
    match ACTIVE_THEME.load(Ordering::Relaxed) {
        1 => ThemePreference::Mint,
        2 => ThemePreference::Dark,
        3 => ThemePreference::Neon,
        _ => ThemePreference::Light,
    }
}

/// Цвета интерфейса: светлая — Fluent-серый + индиго (#5b5ce6), тёмная —
/// #141518 / #ffdb4d / #37b26c, «Светлая мята» — вторая светлая тема
/// (холст #F2F4F7, мята #3FD5C0, глубокий бирюзовый #1B9AAA, графит #1E2024,
/// сигнальный красный #E63946), «Тёмная неон» — тёмная тема на графите
/// (бирюзовый #18C1CD, розовый #FF47A9).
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
    /// Фон primary-кнопок, логотипа, активных переключателей.
    pub(crate) accent: Hsla,
    pub(crate) accent_fg: Hsla,
    /// Цвет ссылок/иконок/статусов поверх светлой поверхности (в «мяте»
    /// глубже, чем primary-мята, иначе текст не читается).
    pub(crate) accent_text: Hsla,
    pub(crate) ok: Hsla,
    pub(crate) err: Hsla,
    pub(crate) warn: Hsla,
    /// Цвет паузы для полосок/статусов незавершённых задач и файлов; `None` —
    /// историческое поведение (задача — `warn`, файл — `muted`).
    /// В «Тёмной неон» — яркий розовый `#FF47A9`.
    pub(crate) paused: Option<Hsla>,
    pub(crate) run: Hsla,
    /// Фон окна для `colors.background` в тёмной теме (в светлых темах фон
    /// полей белый: gpui-component красит поле ввода в `colors.background`).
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
    /// Выбранная карточка задачи в левой панели.
    pub(crate) selected_bg: Hsla,
    pub(crate) selected_border: Hsla,
    /// Плашка автопроверки в списке задач (рядом с названием).
    pub(crate) mark_bg: Hsla,
    pub(crate) mark_fg: Hsla,
    /// Плашка типа задачи в списке: скачивание / выгрузка.
    pub(crate) download_badge_bg: Hsla,
    pub(crate) download_badge_fg: Hsla,
    pub(crate) upload_badge_bg: Hsla,
    pub(crate) upload_badge_fg: Hsla,
    /// В «мяте» — трафаретные стрелки «в лоток / из лотка» (вариант 1 макета).
    pub(crate) tray_badge_icons: bool,
}

pub(crate) fn hx(v: u32) -> Hsla {
    rgb(v).into()
}

pub(crate) fn palette(theme: ThemePreference) -> Pal {
    match theme {
        ThemePreference::Dark => Pal {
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
            accent_text: hx(0xffdb4d),
            ok: hx(0x37b26c),
            err: hx(0xe5484d),
            warn: hx(0xe0b23c),
            paused: None,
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
            selected_bg: hx(0x141518),
            selected_border: hx(0x26282e),
            mark_bg: hx(0xffdb4d).opacity(0.14),
            mark_fg: hx(0xffdb4d),
            download_badge_bg: hx(0x37b26c).opacity(0.16),
            download_badge_fg: hx(0x37b26c),
            upload_badge_bg: hx(0xffdb4d).opacity(0.14),
            upload_badge_fg: hx(0xffdb4d),
            tray_badge_icons: false,
        },
        ThemePreference::Neon => Pal {
            window: hx(0x121318),
            panel: hx(0x181A20),
            detail: hx(0x15171C),
            border: hx(0x272C36),
            border_soft: hx(0x21252D),
            text: hx(0xE9ECF2),
            muted: hx(0x8C95A4),
            card: hx(0x1D2028),
            card_border: hx(0x2B303B),
            accent: hx(0x18C1CD),
            accent_fg: hx(0x04191C),
            accent_text: hx(0x5CDDE7),
            ok: hx(0x18C1CD),
            err: hx(0xFF5D6C),
            warn: hx(0xE0B23C),
            paused: Some(hx(0xFF47A9)),
            run: hx(0x18C1CD),
            field_bg_light: hx(0x101216),
            field_border: hx(0x323946),
            button_bg: hx(0x232832),
            button_hover: hx(0x2B323F),
            button_active: hx(0x323B49),
            danger_bg: hx(0x3A2328),
            danger_hover: hx(0x482A31),
            danger_active: hx(0x563239),
            danger_fg: hx(0xFF8A93),
            selected_bg: hx(0x123038),
            selected_border: hx(0x18C1CD),
            mark_bg: hx(0xFF47A9).opacity(0.16),
            mark_fg: hx(0xFF7FC1),
            download_badge_bg: hx(0x18C1CD),
            download_badge_fg: hx(0x04191C),
            upload_badge_bg: hx(0xFF47A9),
            upload_badge_fg: hx(0x230817),
            tray_badge_icons: true,
        },
        ThemePreference::Mint => Pal {
            window: hx(0xF2F4F7),
            panel: hx(0xF8FAFC),
            detail: hx(0xFFFFFF),
            border: hx(0xD8E1E8),
            border_soft: hx(0xE8EDF2),
            text: hx(0x1E2024),
            muted: hx(0x5E6E7A),
            card: hx(0xFFFFFF),
            card_border: hx(0xDCE4EB),
            accent: hx(0x3FD5C0),
            accent_fg: hx(0x162628),
            accent_text: hx(0x117A87),
            ok: hx(0x137985),
            err: hx(0xE63946),
            // Вариант A макета: вместо грязно-жёлтого #B7791F — сигнальный
            // красный из палитры «Светлой мяты» (пауза задачи и файла).
            warn: hx(0xE63946),
            paused: Some(hx(0xE63946)),
            run: hx(0x1B9AAA),
            field_bg_light: hx(0xFFFFFF),
            field_border: hx(0xBCCBD5),
            button_bg: hx(0xFFFFFF),
            button_hover: hx(0xEEF4F7),
            button_active: hx(0xE2ECF2),
            danger_bg: hx(0xFDEBEC),
            danger_hover: hx(0xFBDDE0),
            danger_active: hx(0xF7CDD1),
            danger_fg: hx(0xC92B39),
            selected_bg: hx(0xE8F8F6),
            selected_border: hx(0x1B9AAA),
            mark_bg: hx(0x117A87).opacity(0.14),
            mark_fg: hx(0x117A87),
            download_badge_bg: hx(0x1B9AAA),
            download_badge_fg: hx(0xFFFFFF),
            upload_badge_bg: hx(0x3FD5C0),
            upload_badge_fg: hx(0x1E2024),
            tray_badge_icons: true,
        },
        ThemePreference::Light => Pal {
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
            accent_text: hx(0x5b5ce6),
            ok: hx(0x1a9b54),
            err: hx(0xd6453a),
            warn: hx(0xc79a2b),
            paused: None,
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
            selected_bg: hx(0xffffff),
            selected_border: hx(0xe1e5ec),
            mark_bg: hx(0x5b5ce6).opacity(0.14),
            mark_fg: hx(0x5b5ce6),
            download_badge_bg: hx(0x1a9b54).opacity(0.16),
            download_badge_fg: hx(0x1a9b54),
            upload_badge_bg: hx(0x5b5ce6).opacity(0.14),
            upload_badge_fg: hx(0x5b5ce6),
            tray_badge_icons: false,
        },
    }
}

/// Перенести палитру макета в глобальную тему gpui-component (кнопки, поля,
/// чекбоксы, прогресс наследуют акцент и цвета из `Pal`).
pub(crate) fn override_palette(cx: &mut App, theme: ThemePreference) {
    let p = palette(theme);
    let dark = theme.is_dark();
    // ВАЖНО: `Theme::global_mut` меняет только `colors`, а компоненты
    // gpui-component 1.2 (Button, Checkbox, Input и др.) рисуют из `tokens`
    // и проекции `gpui_base` — без `Theme::update` кнопки остаются встроенными
    // монохромными (белыми в тёмной, чёрными в светлой). `Theme::update`
    // синхронизирует `colors` → `tokens` → Base и перерисовывает окна.
    Theme::update(cx, |t| {
        let c = &mut t.colors;
        // В светлых темах gpui-component красит поля ввода в colors.background —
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
        // Рамка фокуса: в «мяте» мята слишком светлая — берём глубокий бирюзовый.
        c.ring = if theme.is_mint() {
            p.accent_text
        } else {
            p.accent
        };
        c.input = p.field_border;
        c.title_bar = p.panel;
        c.sidebar = p.panel;
        c.sidebar_border = p.border;
        c.progress_bar = p.run;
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
    });
    // Страховка от регресса: Button/Checkbox рисуют из tokens, а не из colors.
    debug_assert_eq!(Theme::global(cx).tokens.button_primary.color, p.accent);
    debug_assert_eq!(
        Theme::global(cx).tokens.button_primary_foreground.color,
        p.accent_fg
    );
}

pub(crate) fn apply_theme(cx: &mut App, theme: ThemePreference) {
    apply_theme_with_window(cx, theme, None);
}

pub(crate) fn apply_theme_with_window(
    cx: &mut App,
    theme: ThemePreference,
    window: Option<&mut Window>,
) {
    set_active_theme(theme);
    Theme::change(
        if theme.is_dark() {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        },
        window,
        cx,
    );
    override_palette(cx, theme);
}

pub(crate) fn task_status_color(s: TaskStatus, p: Pal) -> Hsla {
    match s {
        TaskStatus::Completed => p.ok,
        TaskStatus::Failed => p.err,
        TaskStatus::Paused | TaskStatus::Canceled => p.paused.unwrap_or(p.warn),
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
        // В «Тёмной неон» прерванный файл (пауза) продолжает полоску ярким розовым.
        FileStatus::Paused => p.paused.unwrap_or(p.muted),
        FileStatus::Pending | FileStatus::Skipped | FileStatus::AlreadyExists => p.muted,
        _ => p.run,
    }
}

#[cfg(test)]
mod tests {
    use super::{file_status_color, hx, palette, task_status_color};
    use yd_core::{FileStatus, TaskStatus, ThemePreference};

    #[test]
    fn mint_palette_uses_teal_colors() {
        let mint = palette(ThemePreference::Mint);
        assert_eq!(mint.window, hx(0xF2F4F7));
        assert_eq!(mint.accent, hx(0x3FD5C0));
        assert_eq!(mint.accent_text, hx(0x117A87));
        assert_eq!(mint.run, hx(0x1B9AAA));
        assert_eq!(mint.text, hx(0x1E2024));
        assert_eq!(mint.err, hx(0xE63946));
        assert_eq!(mint.selected_border, hx(0x1B9AAA));
        assert_eq!(mint.download_badge_bg, hx(0x1B9AAA));
        assert_eq!(mint.download_badge_fg, hx(0xFFFFFF));
        assert_eq!(mint.upload_badge_bg, hx(0x3FD5C0));
        assert_eq!(mint.upload_badge_fg, hx(0x1E2024));
        assert!(mint.tray_badge_icons);

        let light = palette(ThemePreference::Light);
        assert_eq!(light.accent, hx(0x5b5ce6));
        assert_eq!(light.accent_text, light.accent);
        assert!(!light.tray_badge_icons);
        let dark = palette(ThemePreference::Dark);
        assert_eq!(dark.accent, hx(0xffdb4d));
        assert!(dark.window == hx(0x141518));
        assert!(!dark.tray_badge_icons);
    }

    #[test]
    fn neon_palette_uses_teal_and_pink() {
        let neon = palette(ThemePreference::Neon);
        assert_eq!(neon.window, hx(0x121318));
        assert_eq!(neon.panel, hx(0x181A20));
        assert_eq!(neon.detail, hx(0x15171C));
        assert_eq!(neon.accent, hx(0x18C1CD));
        assert_eq!(neon.accent_fg, hx(0x04191C));
        assert_eq!(neon.run, hx(0x18C1CD));
        assert_eq!(neon.accent_text, hx(0x5CDDE7));
        assert_eq!(neon.text, hx(0xE9ECF2));
        assert_eq!(neon.err, hx(0xFF5D6C));
        assert_eq!(neon.selected_bg, hx(0x123038));
        assert_eq!(neon.selected_border, hx(0x18C1CD));
        assert_eq!(neon.download_badge_bg, hx(0x18C1CD));
        assert_eq!(neon.download_badge_fg, hx(0x04191C));
        assert_eq!(neon.upload_badge_bg, hx(0xFF47A9));
        assert_eq!(neon.upload_badge_fg, hx(0x230817));
        assert_eq!(neon.mark_fg, hx(0xFF7FC1));
        assert_eq!(neon.paused, Some(hx(0xFF47A9)));
        assert_eq!(task_status_color(TaskStatus::Paused, neon), hx(0xFF47A9));
        assert_eq!(file_status_color(FileStatus::Paused, neon), hx(0xFF47A9));
        assert_eq!(task_status_color(TaskStatus::Completed, neon), neon.ok);
        assert!(neon.tray_badge_icons);

        for old in [
            palette(ThemePreference::Light),
            palette(ThemePreference::Dark),
        ] {
            assert!(old.paused.is_none());
            assert_eq!(
                task_status_color(TaskStatus::Paused, old),
                old.warn,
                "светлая/тёмная не меняют цвет паузы задачи"
            );
            assert_eq!(
                file_status_color(FileStatus::Paused, old),
                old.muted,
                "светлая/тёмная не меняют цвет паузы файла"
            );
        }
    }

    #[test]
    fn mint_paused_uses_signal_red_instead_of_yellow() {
        let mint = palette(ThemePreference::Mint);
        assert_eq!(mint.warn, hx(0xE63946));
        assert_eq!(mint.paused, Some(hx(0xE63946)));
        assert_eq!(task_status_color(TaskStatus::Paused, mint), hx(0xE63946));
        assert_eq!(file_status_color(FileStatus::Paused, mint), hx(0xE63946));
        // Завершённые и активные остаются бирюзовыми.
        assert_eq!(task_status_color(TaskStatus::Completed, mint), mint.ok);
        assert_eq!(task_status_color(TaskStatus::Running, mint), mint.run);
        assert_eq!(file_status_color(FileStatus::Done, mint), mint.ok);
    }
}
