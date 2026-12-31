# UI-кит Diskorust

Справочник по интерфейсу `yd-app` (`crates/yd-app/src/main.rs`, GPUI + gpui-kit 1.1 /
gpui-component 1.1): палитра, токены темы, готовые приёмы вёрстки. Читать перед любой правкой GUI.

Утверждённые макеты (визуальный эталон): `sketches/index.html` (вариант C — раскладка и цвета),
`sketches/inputs.html` (поля ввода и кнопки — вариант 1, «рамка + приподнятое поле»).

Главное правило: **все цвета берём только из `Pal`** (`palette(theme)`), никаких «магических» `rgb(...)`
в разметке. У `gpui-component` цвета настраиваются один раз в `override_palette()`.

---

## 1. Палитра `Pal` и тема gpui-component

`Pal` — структура в `theme.rs`, значения в `palette(theme: ThemePreference)`; тем четыре: `Light`, `Mint` («Светлая мята»), `Dark`, `Neon` («Тёмная неон»). Активная тема для UI-модулей — `active_theme()` (процессный atomic, выставляется в `apply_theme`/`apply_theme_with_window`), палитра — `palette(active_theme())`.

| Поле | Светлая | Светлая мята | Тёмная | Тёмная неон | Где используется |
|---|---|---|---|---|---|
| `window` | `#eef0f5` | `#F2F4F7` | `#141518` | `#121318` | фон окна (root) |
| `panel` | `#f7f8fb` | `#F8FAFC` | `#181a1e` | `#181A20` | шапка, список задач, шапка журнала |
| `detail` | `#ffffff` | `#FFFFFF` | `#141518` | `#15171C` | панель детали, фон полей настроек (светлые) |
| `card` | `#f7f8fb` | `#FFFFFF` | `#1b1d22` | `#1D2028` | карточки статистики, баннер-карточка, инструкция, инлайн-фон |
| `card_border` | `#e6e9f0` | `#DCE4EB` | `#282b32` | `#2B303B` | рамка карточек, контейнера файлов |
| `border` | `#e1e5ec` | `#D8E1E8` | `#26282e` | `#272C36` | рамки панелей/модалок, дорожка прогресса |
| `border_soft` | `#eef0f5` | `#E8EDF2` | `#23262c` | `#21252D` | разделители строк внутри карточек |
| `text` | `#1a1c20` | `#1E2024` | `#e6e7ea` | `#E9ECF2` | основной текст |
| `muted` | `#737987` | `#5E6E7A` | `#868c98` | `#8C95A4` | подписи, заголовки секций |
| `accent` | `#5b5ce6` | `#3FD5C0` (мята) | `#ffdb4d` | `#18C1CD` (бирюза) | primary-кнопки, активные переключатели, галочки |
| `accent_fg` | `#ffffff` | `#162628` | `#16171a` | `#04191C` | текст на акценте |
| `accent_text` | `= accent` | `#117A87` | `= accent` | `#5CDDE7` | ссылки, статусы/иконки на тёмном/светлом фоне (в «Светлой мяте» глубже, в «Тёмной неон» светлее для контраста) |
| `ok` | `#1a9b54` | `#137985` | `#37b26c` | `#18C1CD` | «готово», проверка хэша |
| `err` | `#d6453a` | `#E63946` | `#e5484d` | `#FF5D6C` | ошибки, журнал |
| `warn` | `#c79a2b` | `#E63946` | `#e0b23c` | `#E0B23C` | пауза, предупреждения; в «Светлой мяте» — сигнальный красный (вариант A, жёлтый `#B7791F` убран) |
| `run` | `#5b5ce6` | `#1B9AAA` | `#ffdb4d` | `#18C1CD` | активные статусы, прогресс, «качается» |
| `paused` | `None` (→ `warn`/`muted`) | `Some(#E63946)` | `None` | `Some(#FF47A9)` | цвет паузы незавершённых задач/файлов: полоска и статус; в «Светлой мяте» — сигнальный красный, в «Тёмной неон» — яркий розовый, в светлой/тёмной — историческое поведение |
| `field_bg_light` | `#ffffff` | `#FFFFFF` | `#141518` | `#101216` | `colors.background` gpui-component (в светлых = фон полей) |
| `field_border` | `#c3c9d6` | `#BCCBD5` | `#3a4150` | `#323946` | `colors.input` — рамка полей и Default-кнопок |
| `button_bg/hover/active` | `#ffffff` / `#f1f3f8` / `#e8ebf2` | `#FFFFFF` / `#EEF4F7` / `#E2ECF2` | `#262b34` / `#2f3542` / `#3a4150` | `#232832` / `#2B323F` / `#323B49` | обычная кнопка |
| `danger_bg/hover/active`, `danger_fg` | `#fdeceb` / `#fbe0de` / `#f8d3d0`, `#b93a30` | `#FDEBEC` / `#FBDDE0` / `#F7CDD1`, `#C92B39` | `#3a2224` / `#472a2d` / `#543135`, `#ff8a80` | `#3A2328` / `#482A31` / `#563239`, `#FF8A93` | кнопка `.danger()` |
| `selected_bg` / `selected_border` | `detail` / `border` | `#E8F8F6` / `#1B9AAA` | `detail` / `border` | `#123038` / `#18C1CD` | выбранная карточка задачи |
| `mark_bg` / `mark_fg` | `accent_text` 14% / `accent_text` | `#117A87` 14% / `#117A87` | `accent_text` 14% / `accent_text` | `#FF47A9` 16% / `#FF7FC1` | плашка автопроверки у названия задачи (`Nм`) |
| `download_badge_bg/fg` | `ok` 16% / `ok` | `#1B9AAA` / `#FFFFFF` | `ok` 16% / `ok` | `#18C1CD` / `#04191C` | бейдж скачивания (22×22) |
| `upload_badge_bg/fg` | `accent` 14% / `accent` | `#3FD5C0` / `#1E2024` | `accent` 14% / `accent` | `#FF47A9` / `#230817` | бейдж выгрузки (22×22) |
| `tray_badge_icons` | `false` | `true` | `false` | `true` | трафаретные стрелки в лоток/из лотка (`ICON_DOWNLOAD_TRAY_SVG` / `ICON_UPLOAD_TRAY_SVG`); в Light/Dark — залитые `ICON_DOWN_SVG` / `ICON_UP_SVG` |

`override_palette(cx, theme)` переносит палитру в тему gpui-component (обязательно **после каждого**
`Theme::change`, т.к. `Theme::change` сбрасывает цвета к встроенной теме). В gpui-component 1.2
тема хранится в двух слоях: `Theme::colors` (`ThemeColor`) и `Theme::tokens` (`ThemeTokens` —
разрешённые цвета/градиенты, из которых рисуют Button, Checkbox, Input, Progress и др.), плюс
проекция `gpui_base::Theme` для скроллбаров/ручек. **Менять цвета можно только через
`Theme::update(cx, |theme| { … })`**: он сверяет `colors` до/после и синхронизирует `tokens`,
пересобирает `gpui_base` и перерисовывает окна. Прямая правка `Theme::global_mut(cx)` меняет
только `colors` — `tokens.button_primary` и т.п. остаются встроенными (primary-кнопки становятся
белыми в тёмной теме и чёрными в светлой, хотя кастомные `Pal`-элементы уже правильные).

```rust
Theme::update(cx, |theme| {
    let c = &mut theme.colors;
    c.background = if theme.is_dark() { p.window } else { p.field_bg_light }; // в светлых темах из background красится фон Input!
    c.foreground = p.text;  c.border = p.border;
    c.muted = p.card;       c.muted_foreground = p.muted;
    c.secondary = p.card;   c.secondary_foreground = p.text;
    c.primary = p.accent;   c.primary_foreground = p.accent_fg;
    c.primary_hover = p.accent; c.primary_active = p.accent;
    c.ring = if mint { p.accent_text } else { p.accent }; // mint — ThemePreference::is_mint() (вне замыкания)
    c.input = p.field_border; // рамка Input и Default-кнопок (+ фон Input в dark: mix с transparent 0.3)
    c.title_bar = p.panel;  c.sidebar = p.panel;  c.sidebar_border = p.border;
    c.progress_bar = p.run;
    c.danger = p.err;
    c.button = p.button_bg; c.button_hover = p.button_hover; c.button_active = p.button_active;
    c.button_foreground = p.text;
    c.button_primary = p.accent; c.button_primary_hover = p.accent;
    c.button_primary_active = p.accent; c.button_primary_foreground = p.accent_fg;
    c.button_danger = p.danger_bg; c.button_danger_hover = p.danger_hover;
    c.button_danger_active = p.danger_active; c.button_danger_foreground = p.danger_fg;
    c.list_hover = p.card;  c.list_even = p.panel;
});
```

### Квирки gpui-component (почему так настроено)
- **Два слоя темы (1.2)**: `Theme::colors` + `Theme::tokens` + `gpui_base::Theme`. Компоненты
  (`Button::primary()` → `cx.theme().tokens.button_primary`, `Checkbox` → `tokens.primary`,
  `Progress` → `tokens.progress_bar` и т.д.) читают `tokens`, а не `colors`. После правки палитры
  обязательно `Theme::update(cx, |theme| …)`, а не `Theme::global_mut(cx)`. Это была причина
  «в теме меняются только самодельные элементы, а кнопки остаются белыми/чёрными» (исправлено
  29.12.2026). Проверка после правки палитры: в тёмной/светлой теме primary-кнопка «Скачать» в
  шапке имеет цвет `accent` (`#18C1CD` в «Тёмной неон», `#3FD5C0` в «Светлой мяте»), а не белая/чёрная.
- **Input**: фон поля = `colors.input` (в тёмной теме `input.mix(transparent, 0.3)`) и в светлой теме —
  `colors.background`; рамка = `colors.input`; рамка фокуса = `colors.ring`. Один токен `input` на рамку
  поля и рамку Default-кнопки. Поэтому светлый фон полей = `colors.background`, а не `p.input_bg`.
- **Default-кнопка**: фон = `colors.button`, рамка = `colors.input`, текст = `colors.button_foreground`.
  Если `button == фон панели`, кнопка «сливается» (было в тёмной теме: панель `#1b1d22` = `card`).
- **Danger-кнопка**: фон и рамка = `colors.button_danger`, текст = `colors.button_danger_foreground`.
- **Ghost-кнопка**: прозрачный фон (шапка — «Настройки», «Скрыть» и т.п.).
- **Активный переключатель** (тема, ГБ/МБ): `.primary()` на выбранном, обычная кнопка на остальных.
- `Theme::change(mode, window, cx)` перезагружает встроенную тему → **всегда** звать `override_palette(cx, theme)` следом (в коде — `apply_theme` / `apply_theme_with_window`); внутри `override_palette` — только `Theme::update`, не `Theme::global_mut`.
- В render палитра берётся как `palette(active_theme())`; `Theme::global(cx).mode.is_dark()` для выбора палитры больше не используется (Mint — светлый режим gpui с собственной палитрой).

---

## 2. Типографика, отступы, радиусы

- Шрифты: интерфейс — системный (наследуется), пути/числа/время — `.font_family("Consolas")`.
- Размеры: заголовок детали/модалки `text_lg` (BOLD); название задачи в списке, значения карточек `text_sm`
  (SEMIBOLD/обычный); всё второстепенное, подписи, таблица файлов, журнал — `text_xs`; заголовки секций
  («ЗАДАЧИ · N», «ФАЙЛЫ · N», «ЖУРНАЛ · N») — `text_xs` + `SEMIBOLD` + `muted`.
- Радиусы: мелкие элементы 8 (`rounded(px(8.))`), строки задач/карточки 9–10, модалки 12–14,
  полосы прогресса `rounded(px(2.))` (инлайн) — `Progress` компонент скруглён сам.
- Отступы: панель детали `p_4` + `gap_2`; карточки `px_3 py_2`; строки таблиц `px_3 py_2`; шапка окна `h(px(56.)).px_4()`.
- Выравнивание чисел вправо: `div().w(px(N)).flex().justify_end()`.

---

## 3. Каркас окна

```
root (flex col, size_full, bg window, text sm)
├─ render_header      h=56, bg panel, border_b — одна панель: логотип+Diskorust,
│                     поле ссылки (w 390), «Выбрать папку…» (+ чип пути), «Скачать»,
│                     растяжка, «Настройки» (подключение — в полоске журнала)
├─ [баннер убран — сообщения идут в журнал]
├─ div(flex_1 min_h_0): h_resizable("main-split") + ResizableState
│    ├─ resizable_panel(size 360, range 240..680) → render_master
│    └─ resizable_panel → render_detail
├─ render_log         сворачиваемый журнал внизу (bg panel, border_t)
├─ [оверлей] render_settings   (absolute поверх всего, если settings_open)
└─ [оверлей] render_confirm    (модалка подтверждения удаления, если confirm_delete)
```

Модалки-оверлеи: `div().id("…-backdrop").absolute().top_0().left_0().w_full().h_full().bg(hsla(0.,0.,0.,0.45))
.flex().items_center().justify_center().on_click(…закрыть…).child(div().id("…-panel")
.on_click(cx.listener(|_, _, _, cx| cx.stop_propagation())).w(px(560.)).max_w(relative(0.9))
.bg(panel_bg /* светлая: pal.detail, тёмная: pal.card */).rounded(px(12.)).border_1()
.border_color(pal.border).p_4().flex().flex_col().gap_3() …)`

---

## 4. Готовые компоненты (рецепты)

### Шапка (`render_header`) — одна панель
- Всё в одной строке h=56: логотип `img(icon_image())` 36×36 `rounded(px(9.))` — для светлых тем `assets/logo-black.png` (чёрная плитка, вариант BLACK), для тёмных — `assets/logo-white.png` (белая плитка, вариант WHITE); иконка приложения/окна/`.exe` — `assets/icon.png` / `icon.ico` из чёрной плитки; +
  название «Diskorust» (`text_lg` BOLD, без подписи), поле ссылки `div().id("url-wrap").w(px(390.))`
  (placeholder короткий: «Публичная ссылка (Яндекс.Диск, Mail.ru, Google Диск)»),
  кнопки «Выбрать папку…» и «Скачать» (primary), при выбранной папке — чип `→ путь` с «×»
  (`max_w 220`), растяжка `flex_1()`, ghost-кнопка «Настройки».
  Отдельной строки добавления, подсказки «Куда скачивать» и плашки подключения в шапке нет
  (папка по умолчанию — в «Настройках», подключение — в полоске журнала).
- «Настройки» — `Button::new("settings").ghost()`.

### Кнопки
```rust
Button::new("id").label("Скачать").primary()           // акцент
Button::new("id").label("Обзор…")                       // обычная (рамка+белая/приподнятая)
Button::new("id").label("Удалить").danger()             // мягкая красная
Button::new("id").label("Настройки").ghost()            // без фона
Button::new("id").label("ГБ").primary()                 // активный пункт переключателя
```
- Действия задачи (`render_actions(status, id, name, has_done, cx)`): «Пауза» — для активных
  (Queued/Scanning/Running/Verifying); «Продолжить» (primary) — для `Paused` **и `Failed`**
  (докачка после ошибки); «Проверить хэши» — только если задача не активна **и есть готовые файлы**
  (`has_done = detail.files.iter().any(|f| f.status == FileStatus::Done)`); «Удалить» — всегда.
  Verify-only в движке проверяет только скачанные файлы (Done / Failed без `.part`), а недокачанную
  задачу по итогу оставляет `Paused`.
- Любое фоновое действие задачи — через `this.act(ok_msg, move |svc| async move { … })`:
  `act` пишет в журнал и успех (`ok_msg`), и ошибку.
- Деструктивное — только через модалку `render_confirm` (кнопка открывает подтверждение, в подтверждении —
  `act(… svc.remove(&id) …)`).

### Полоса прогресса
- Задача/файл в списке: `Progress::new(id).value(pct).color(task_status_color(status, pal))`
  (`task_status_color`: Completed→ok, Failed→err, Paused/Canceled→`paused`/warn, иначе run).
- Инлайн-полоса в строке таблицы файлов (без компонента):
  `div().w(px(100.)).h(px(4.)).rounded(px(2.)).bg(pal.border).overflow_hidden()` + ребёнок
  `div().h_full().w(relative(frac.clamp(0.0,1.0))).bg(file_status_color(status, pal)).rounded(px(2.))`
  (`relative(frac)` — доля ширины; при `frac == 0` ребёнка не добавлять).

### Карточки статистики (`render_detail`)
4 карточки в ряд (`flex().flex_row().gap_2()`), каждая: `flex_1 min_w_0 bg(pal.card) border_1
border_color(pal.card_border) rounded(px(10.)) px_3 py_2` → значение `text_sm SEMIBOLD text` + подпись `text_xs muted`.
Порядок: скачано · осталось · файлов · скорость (`Мбит/с`). Единицы — `self.total_fmt.format_counter(...)`
/ `self.files_fmt.format_size(...)` (`ByteFormat` в `yd-core`).

### Строка «Папка: …» и ссылки
Кликабельный текст: `div().id("open-dest").cursor_pointer().flex_1().min_w_0().text_xs().text_color(pal.muted)
.whitespace_normal().hover(|s| s.text_color(pal.accent)).child(текст).on_click(…)`:
- папка → `this.open_folder(path, cx)` (`explorer.exe <path>`, нет папки → запись в журнал);
- ссылка → `this.open_url(url, cx)` (только `http/https`; `explorer.exe <url>`);
- у `.id()` обязателен — hover работает только на интерактивных элементах.

### Список задач (`render_master`)
- Панель `bg(pal.panel)`, заголовок «ЗАДАЧИ · N» (`px_4 pt_3 pb_2 text_xs SEMIBOLD muted`),
  прокрутка `id("task-list") flex().flex_col().gap_1().overflow_y_scroll()`.
- Строка задачи: `id(format!("task-row-{i}")).cursor_pointer().p_2().rounded(px(9.)).flex().flex_row()
  .items_center().gap_2() .hover(|s| s.bg(pal.card)).on_click(select)`; выбранная — `bg(pal.detail).border_1()
  .border_color(pal.border)`. Тело — колонка `flex().flex_col().gap_1().flex_1().min_w_0()`:
  строка 1 — [текст статуса, только если статус не Running/Paused] + название (`task_title(t)` — title или
  «Задача <8>») + справа `{pct}%`; полоса `Progress`; мета `{done}/{total} файлов · {done} / {total}` (в единицах счётчика).
- **Кнопка «пауза / продолжить» (утверждённый вариант B):** круглая 30×30 справа по центру карточки
  (`div().id(format!("task-toggle-{i}")).cursor_pointer().flex_none().w(px(30.)).h(px(30.)).rounded_full()
  .border_1()…`), иконки — **залитые** SVG из констант `ICON_PAUSE_SVG` / `ICON_PLAY_SVG` (в наборе Lucide они
  контурные, поэтому рисуем свои `fill="currentColor"`): `Icon::default().data(icon_svg).with_size(px(15.)).text_color(icon_fg)`
  (`gpui_kit::component::{Icon, Sizable as _}`), `fill="currentColor"` красится через `text_color`. Цвета: светлая —
  `bg(pal.button_bg)`, рамка `pal.field_border`, иконка `pal.text`, hover — `pal.button_hover` + рамка `pal.accent`;
  тёмная — жёлтая заливка `pal.accent`, иконка `pal.accent_fg`, hover `pal.accent.opacity(0.85)`. Показывается
  только для статусов Queued/Scanning/Running/Verifying/`Paused`; `on_click` начинается с `cx.stop_propagation()`
  (чтобы не выбирать задачу), действие — `this.act("Пауза: …" / "Продолжено: …", …)`.

### Таблица файлов (`render_detail`)
Шапка внутри прокручиваемой карточки (`id("files") overflow_y_scroll()`):
`px_3 py_1 bg(pal.card) border_b_1 border_color(pal.border_soft) text_xs SEMIBOLD muted`, колонки и ширины:
`ПУТЬ` (`flex_1 min_w_0`, Consolas), `РАЗМЕР` (`w(px(84.)).flex().justify_end()`),
`ПРОГРЕСС` (`w(px(150.))`: полоса 100px + `%` в `w(px(36.))`), `СКОРОСТЬ` (`w(px(84.))`), `СТАТУС` (`w(px(92.))`).
Строка: `px_3 py_2 border_b_1 border_color(pal.border_soft)`; путь — `common_root(...)` + `strip_prefix`
(общую корневую папку ссылки не показываем); `%` для `Pending` — «—»; скорость только у `Downloading`
(из `self.file_speed`, иначе «—»); ошибка файла — отдельной строкой `text_xs pal.err`.
Показывается максимум 400 строк + «…и ещё N файлов».

### Журнал (`render_log`, внизу окна)
В полоске журнала справа от «ЖУРНАЛ · N» — **подключение**: `div().id("conn")…max_w(px(520.)).truncate()
.text_xs().text_color(pal.muted).hover(|s| s.text_color(pal.text))` без собственного `on_click` (клик по
полоске по-прежнему сворачивает/разворачивает журнал, событие всплывает к шапке). По ПКМ —
`context_menu`: «Проверить подключение» (`entity.update(cx, |this, cx| this.request_connection())`,
через `cx.entity()`) и «Показать IP»/«Скрыть IP» (`Rc<Cell<bool>>`). Журнал **по умолчанию свёрнут**,
состояние запоминается в настройках (`AppSettings.log_open`, `toggle_log` шлёт `PATCH /api/v1/settings`).

`LogEntry { time, text, error }`, новые сверху, максимум 500. Пишется через `push_log(text)` (или
`pending_msg: Arc<Mutex<Vec<String>>>` из фоновых потоков — забирается в `refresh()`). Ошибкой считается
текст с «Ошибка…», «Не удалось…», «Токен не принят…», «…не создана». Сворачивание: `log_open`, клик по
шапке (`id("log-header") cursor_pointer hover bg(pal.card)`), в шапке «ЖУРНАЛ · N» + «Свернуть/Развернуть»,
тело — список `id("log-list") h(px(150.)) overflow_y_scroll()`, строка: время `w(px(56.))` Consolas muted +
текст `flex_1 whitespace_normal` (`pal.err` для ошибок).

### Поля ввода и чекбокс
```rust
div().flex_1().min_w_0().child(Input::new(&self.url_input))       // InputState создаётся в Root::new
Checkbox::new("settings-verify").checked(self.verify_setting)
    .label("Проверять хэши при скачивании (SHA-256 / MD5)")
    .on_click(cx.listener(|this, v: &bool, _w, cx| this.on_toggle_verify(*v, cx)));
```
Чекбокса в строке добавления нет: проверка хэшей — общая настройка (включена по умолчанию; хэш считается на лету при скачивании).

**Всплывающая подсказка (пример — над галкой проверки хэшей):** обёртка `div().relative()`;
на строке `div().id("verify-row").on_hover(listener)`, где listener — `cx.entity()` + `entity.update(cx, |this, cx| …)`
(у `on_hover` сигнатура `Fn(&bool, &mut Window, &mut App)`, `cx.listener` не подходит), подсказка — соседний
`div().absolute().left(px(0.)).bottom(px(30.)).w(px(452.))…` с фоном `pal.button_bg` + рамка `pal.border`
(показывается только при `self.verify_hover`; абсолютное позиционирование, чтобы не сдвигать вёрстку).
Enter в поле = нажать главную кнопку (как «Скачать»):
```rust
cx.subscribe_in(&url_input, window, |this, _input, ev: &InputEvent, window, cx| {
    if matches!(ev, InputEvent::PressEnter { .. }) { this.on_add(window, cx); }
}).detach();
```
Клик по любому месту вне поля снимает фокус (подсветку и курсор): на корне окна —
`div().id("root")…on_mouse_down(MouseButton::Left, cx.listener(|_, _: &MouseDownEvent, window, cx| { window.blur(cx); }))`,
а каждое поле ввода обёрнуто в `div().id("…-wrap").on_mouse_down(MouseButton::Left, cx.listener(|_, _: &MouseDownEvent, _w, cx| cx.stop_propagation()))`,
чтобы клик по самому полю не всплывал до корня и не снимал фокус сразу же. Новые поля ввода — оборачивать так же.

Многострочные подсказки/инструкции — `div().flex_1().min_w_0().whitespace_normal().child(...)`,
для шагов — «номер + flex_1 текст» в `flex().flex_row().items_start().gap_1()`.

### Тикер и живые данные
- В `Root::new` — `cx.spawn_in(window, async move |this, cx| loop { timer(250ms).await; this.update_in(… refresh(); cx.notify()) })`.
  4 Гц обновления достаточно для всех счётчиков.
- `refresh()`: `list_tasks()` → `tasks`; `task_detail(selected, false)` → `detail`; `update_speed()` (скорость задачи,
  EMA α=0.35 по приращению `done_bytes`), `update_file_speeds()` (скорости файлов, `FileSpeed` по `idx`),
  разбор `pending_msg`, `default_dir`/`total_fmt`/`files_fmt` из `svc.settings()`.
- Скорость → Мбит/с: `bps * 8.0 / 1_000_000.0`; формат `{:.1}` (<100) / `{:.0}` (≥100); неактивно — «—».

### Подтверждение и настройки (образцы модалок)
`render_confirm` — «Удалить задачу?»: пояснение «Скачанные файлы останутся на диске — удаляется только
задача из списка. Недокачанные .part-файлы этой задачи будут удалены.», кнопки «Отмена» / «Удалить» (danger).
`render_settings` — оверлей с секциями (Тема · Единицы счётчика · Единицы файлов · Папка по умолчанию ·
Аккаунт Яндекс.Диска с кнопкой «Как подключить аккаунт?» и инструкцией; вкладка «Подключение» с карточкой Google Диска и API-ключом). Сохранение — через `svc.update_settings(&SettingsPatch{…})`
в `rt.spawn`, итог в `pending_msg`.

### Текст-ссылки и «внешние» действия
`open_url(url, cx)` — `explorer.exe <url>` (валидация `https://`/`http://`), `open_folder(path, cx)` —
`explorer.exe <path>` (нет папки — `push_log("Папка ещё не создана: …")`).

---

## 5. Чек-лист для новой фичи в GUI
1. Цвета — только из `Pal`; если нужен новый смысловой цвет — добавить поле в `Pal`/`palette` и (если это
   компонент gpui-component) в `override_palette`.
2. Деструктивное действие — через модалку с пояснением последствий.
3. Результат/ошибки действия — в журнал (`act(ok_msg, …)` или `push_log`) — баннера больше нет.
4. Живые данные — в `refresh()` по тику 250 мс; снимки брать из `svc`; асинхронные операции — через `self.rt.spawn`.
5. Проверить все четыре темы: светлая, «Светлая мята», тёмная, «Тёмная неон» (`palette(theme)`, `override_palette`).
6. Сверять с макетами `sketches/index.html` (C) и `sketches/inputs.html` (вариант 1); новые макеты —
   в `sketches/*.html` и открывать в панели предпросмотра до реализации.
7. Сборка: `cargo build -p yd-app`; не убивать запущенный GUI без проверки `diskorust-cli status` (активные задачи > 0 —
   спросить автора); визуально проверяет Автор (скриншоты GUI не снимать).
