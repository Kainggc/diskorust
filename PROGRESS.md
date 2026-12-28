# PROGRESS.md — журнал (новые записи сверху)

## 28.12.2026 — список файлов: прогресс, скорость и путь без корневой папки (сессия 8, доп. 11)
- Отдельная сущность «Потоки» отклонена (один поток = один файл; число активных и так видно по файлам) — макет `sketches/streams.html` удалён.
- Таблица файлов в детали: шапка «ПУТЬ · РАЗМЕР · ПРОГРЕСС · СКОРОСТЬ · СТАТУС»; в строке — полоска прогресса по `bytes_done/size` цветом статуса (акцент/зелёный/красный/жёлтый/серый) с %, и скорость файла в Мбит/с.
- Скорости файлов считаются в GUI (`FileSpeed`, `update_file_speeds()` — EMA α=0.35 по приращению `bytes_done` активных файлов; `snapshot_files` отдаёт живые байты из атомиков), для неактивных — «—».
- Путь в списке показывается без общей корневой папки ссылки (`common_root`: общий первый компонент у всех показанных файлов, если внутри него есть путь; `strip_prefix`).

## 28.12.2026 — макеты визуализации потоков загрузки (сессия 8, доп. 10)
- `sketches/streams.html`: три варианта показа реальной работы воркеров (16 потоков, живая симуляция, светлая/тёмная тема, сворачивание): A — полоса из 16 столбиков под прогрессом задачи (высота = прогресс файла потока, hover — файл и скорость; свёрнуто — строка «ПОТОКИ · 13 из 16» + мини-полоса); B — таблица потоков (№ / файл / полоса / % / скорость, прокрутка); C — плитка карточек потоков (акцентная рамка у качающих, зелёная у проверки хэша, приглушённые свободные; свёрнуто — heat-strip из 16 сегментов). Открыто на утверждение в панели предпросмотра.
- Для реализации понадобится: движок отдаёт снимок назначений воркеров (id потока → idx файла, байты, скорость, состояние run/verify/idle) в `TaskDetail` и в событиях 4 Гц; GUI рисует выбранный вариант в детали задачи.

## 28.12.2026 — Enter в поле ссылки запускает загрузку (сессия 8, доп. 9)
- В строке добавления нажатие Enter в поле ссылки делает то же, что кнопка «Скачать»: `cx.subscribe_in(&url_input, …)` на `InputEvent::PressEnter` → `on_add` (сигнатура `on_add` больше не требует `ClickEvent`).
- История git переписана по правилу «1 коммит = 1 фича»: смешанные коммиты 28.12 разделены (фикс ссылок Яндекса отдельно от удаления токена; скорость отдельно от пути; название из ссылки / переименование / кликабельная ссылка отдельно; движок удаления отдельно от UX отмены); старые записи PROGRESS восстановлены. Итоговый код до этого коммита побайтно совпадает с прежним HEAD.

## 28.12.2026 — убрана «Отменить», «Удалить» с подтверждением (сессия 8, доп. 8)
- GUI: кнопка «Отменить» убрана (пауза/продолжить — временно, удалить — окончательно); «Удалить» открывает модалку подтверждения с пояснением: скачанные файлы остаются на диске, удаляется только задача, недокачанные .part удаляются. CLI: подкоманда `yd cancel` убрана (в API/MCP команда остаётся).

## 28.12.2026 — удаление задачи в движке: чистка .part и запрет записи в Store (сессия 8, доп. 8)
- `Engine::remove` удаляет `.part`-файлы незавершённых файлов задачи (готовые файлы остаются), помечает рантайм `removed` (AtomicBool) — тикер и `finish()` больше не пишут в Store после удаления.

## 28.12.2026 — журнал действий внизу окна (сессия 8, доп. 7)
- Баннер над панелями убран; сворачиваемая панель «ЖУРНАЛ · N» внизу окна (`log: Vec<LogEntry>` новые сверху, время `ЧЧ:ММ:СС` через chrono, ошибки красным, скролл 150 px, `log_open` по умолчанию развёрнут, клик по шапке сворачивает).
- В журнал пишутся все действия (создание, пауза/продолжить/проверить хэши/удалить через `act(ok_msg, …)`, переименование, аккаунт, настройки, ошибки); `pending_msg` — очередь `Vec<String>`.

## 28.12.2026 — кликабельная ссылка и чистый подзаголовок задачи (сессия 8, доп. 6)
- Ссылка в подзаголовке детали кликабельна → браузер по умолчанию (`explorer.exe <url>`, только http/https); убраны дублирующие «N файлов · объём» (они есть в карточках).

## 28.12.2026 — переименование задачи (сессия 8, доп. 6)
- `Engine::rename_task`, `AppService::rename_task`, `PATCH /api/v1/tasks/{id}/title` (`RenameTaskRequest`), `ControlClient::rename_task`, CLI `yd rename <id> [название]`, MCP `yd_rename_task`; GUI: кнопка «Переименовать» у заголовка → инлайн-поле «Сохранить/Отмена» (пустое — сброс названия).

## 28.12.2026 — название задачи из имени корня публичной ссылки (сессия 8, доп. 6)
- `Task.title: Option<String>` (`#[serde(default)]`), `ScanResult::Done { root_name, files }` (Яндекс: `public_meta.name`, Mail.ru: `meta.name`); движок задаёт название после обхода и подтягивает имя корня для старых задач без названия при возобновлении; `TaskRuntime.title` (Mutex), `snapshot()` его отдаёт; `yd list` печатает название; GUI показывает название (иначе «Задача …»).

## 28.12.2026 — полный путь к папке под статистикой, клик открывает проводник (сессия 8, доп. 5)
- Строка «Папка: <полный путь>» под карточками (перенос без обрезки), кликабельна (hover — акцент) → `explorer.exe <папка>`; если папки ещё нет — сообщение.

## 28.12.2026 — скорость загрузки в карточке статистики (сессия 8, доп. 5)
- `SpeedCalc` + `update_speed()` (EMA α=0.35 по приращению `done_bytes` между тиками 250 мс), `speed_mbits()` = байт/с × 8 / 1e6; карточка «скорость» (`12.4 Мбит/с`, ≥100 — без десятой, «—» когда задача не качает).

## 28.12.2026 — единицы измерения ГБ/МБ в настройках (сессия 8, доп. 4)
- `yd-core`: `ByteFormat { Gb, Mb }` (`format_counter`, `format_size`, `label`), поля `AppSettings.total_format` (по умолчанию **mb**) и `AppSettings.files_format` (по умолчанию **gb**), `#[serde(default)]`; тест `byte_format_gb_and_mb`.
- `yd-service`: `SettingsPatch.total_format/files_format`, `update_settings` применяет; API и MCP `yd_get_settings` отдают поля. CLI: `yd settings` печатает единицы, флаги `--total-format gb|mb`, `--files-format gb|mb`.
- GUI «Настройки»: два переключателя ГБ/МБ — «Единицы общего счётчика» и «Единицы размеров файлов в списке» (активная — `.primary()`), сохраняются через `PATCH /api/v1/settings`.

## 28.12.2026 — прогресс в мегабайтах (сессия 8, доп. 3б)
- Живые счётчики (строка под полосой, карточки «скачано»/«осталось», мета списка задач) переведены в МБ с десятыми — цифры заметно меняются на каждом тике обновления (4 Гц); объём задачи и размеры файлов оставлены в ГБ.

## 28.12.2026 — редизайн GUI по макету C (сессия 8, доп. 3)
- Палитра макета: `Pal`/`palette(dark)` (светлая: окно #eef0f5, панели #f7f8fb, деталь #ffffff, акцент #5b5ce6; тёмная: #141518/#181a1e/#1b1d22, акцент #ffdb4d) и `override_palette()` — переносит цвета в токены gpui-component после каждого `Theme::change`.
- Шапка с логотипом «Y», список задач карточками (hover, выбранная — фон detail + рамка), прогресс цветом статуса; деталь: заголовок + статус, 4 карточки статистики, файлы карточкой с моноширинными путями; «Настройки» на палитре.

## 28.12.2026 — удаление токена Яндекс.Диска из Windows (сессия 8, доп. 2)
- `AccountResponse.token_present: bool` (`dto.rs`, `service.rs::token_present()`, `server.rs`), тесты control_api обновлены.
- GUI «Настройки»: если токен в Windows сохранён, а аккаунт не подключён — предупреждение и кнопка «Удалить токен из Windows»; «Выйти» удаляет токен и сообщает об этом.
- CLI `yd logout` печатает «Аккаунт отключён, токен удалён из Windows.»

## 28.12.2026 — фикс скачивания по ссылкам Яндекса: public_key = полная ссылка (сессия 8, доп. 2)
- Причина «не работает» на ссылке `https://disk.yandex.ru/d/AbCdEfGhIjKlMn`: API Яндекса (2026) не принимает короткий ключ — `public_key=AbCdEfGhIjKlMn` → 404 `DiskNotFoundError`; работает `public_key=<полная ссылка>` или «непрозрачный» ключ из ответа (`…==`).
- `yd-api::link::extract_public_key` возвращает нормализованный URL ссылки (схема+хост+путь, без query/fragment); «голый» короткий ключ → `https://disk.yandex.ru/d/<ключ>`. Тесты link.rs обновлены.
- PLAN.md: зафиксирован факт про `public_key`. Живая проверка: обход ссылки через `yd download` → 3 файла (31.8 ГБ), задача отменена после проверки сканирования.

## 28.12.2026 — портативность: данные рядом с программой (сессия 8, доп.)
- Просьба автора: все данные — в папке с программой (портативно по умолчанию).
- `AppPaths::resolve()`: `data_dir` = папка исполняемого файла (`current_exe().parent()`, фоллбэк — текущий каталог); переопределяется `YADIRUST_DATA_DIR`. `state.db`, `control.json`, `logs\` теперь лежат рядом с `yadirust.exe` (в dev-сборке — в `target/debug`).
- Перенос старых данных: `ensure_dirs()` вызывает `migrate_legacy()` — если рядом с программой ещё нет `state.db`, а в `%APPDATA%\YaDiskRust` он есть, файл переносится (rename, при неудаче copy+remove), логи — переезжают; `control.json` не переносится (он от старого процесса).
- Проверено: старый GUI остановлен, новый запущен (PID 31232) — `state.db` (73728 байт) и `control.json` появились в `target/debug`, старый `%APPDATA%\YaDiskRust` остался только со stale `control.json` и пустым `logs` (удалены); `yd settings` показывает прежние настройки (`папка по умолчанию: C:\Users\User\Downloads\yadirust`), `yd status` работает.
- Доки: PLAN/REQUIREMENTS/README обновлены.

## 28.12.2026 — этап 9: аккаунт Яндекс.Диска (токен, инфо, список своего диска) (сессия 8)
- `yd-api`: токен в `DiskClient` теперь в `Arc<RwLock<Option<String>>>` (клоны клиента — движок и сервис — видят смену токена); `set_token(&self)`, `token()`. `DiskInfo/User/PublicMeta/ResourceList/Link` получили `Serialize`.
- `yd-service`: `account.rs` — хранение токена в диспетчере учётных данных Windows (`keyring 4.2`, service `yadirust`, user `yandex-disk-oauth-token`); `AppService::with_options(paths, api_base, persist_token)` (в тестах false — Credential Manager не трогается), при старте подхватывает токен из keyring. Методы `account_info()` (401/NoToken если токена нет), `set_token()` (проверка `GET /v1/disk`, при ошибке откат, при успехе сохранение в keyring), `logout()` (сброс токена и записи), `list_remote(path, limit, offset)`.
- Контрольный API: `GET/DELETE /api/v1/account`, `POST /api/v1/account/token` (`SetTokenRequest {token}` → 400 bad_token на неверный), `GET /api/v1/remote?path=&limit=&offset=`; `ControlClient`: `account()`, `set_token()`, `logout()`, `list_remote()`.
- CLI: `yd account`, `yd login <токен>`, `yd logout`, `yd remote [path] [--limit N] [--offset N]`.
- MCP: `yd_get_account` и `yd_list_remote` больше не заглушки (реальные данные через контрольный API; у list_remote параметры path/limit/offset).
- GUI «Настройки» → секция «Аккаунт Яндекс.Диска»: не подключён — маскированный ввод токена + «Сохранить токен» (проверка идёт через сервис; ошибка — баннером), подключён — «логин · занято X из Y» + «Выйти». Аккаунт запрашивается в фоне при старте и после действий.
- Тесты: `cargo test -p yd-service` — 3 юнит + 3 интеграционных (новый `account_token_flow_and_remote_listing`: нет токена → 400 no_token; плохой токен → 400 bad_token; хороший → connected, login tester, лимиты; list_remote отдаёт `file.txt`; logout → отключён). Правка теста oauth под новое имя устройства (`Yadirust`). Все тесты workspace зелёные.
- Проверено вживую: GUI запущен (PID 8772), `yd account` → «Аккаунт не подключён. Подключить: yd login <OAuth-токен>», новые команды в `yd --help`. С реальным токеном Яндекса не проверялось (токен вводит Автор в «Настройках»).
- Дальше по плану: этап 10 — выгрузка на свой Диск + публичная ссылка (`publish` → `public_url`), затем device flow (нужен client_id).

## 28.12.2026 — папка по умолчанию «yadirust», кнопка «Выбрать папку…» + подсказка (сессия 7, доп. 8)
- `AppSettings::default_download_dir()`: папка по умолчанию теперь `Загрузки\yadirust` (было `YaDiskRust`); тест yd-core обновлён; доки (PLAN/REQUIREMENTS/TASKS) поправлены. Каталог данных `%APPDATA%\YaDiskRust` не менялся.
- GUI: кнопка в строке добавления переименована в «Выбрать папку…», подсказка под строкой: «Куда скачивать: по умолчанию — <путь> (сменить — в «Настройках»). Кнопка «Выбрать папку…» — скачать эту загрузку в другую папку (не по умолчанию).»
- Пересобрано и перезапущено (PID 42088); `yd settings` → «папка по умолчанию: C:\Users\User\Downloads\yadirust».

## 28.12.2026 — системный диалог выбора папки (rfd) (сессия 7, доп. 7)
- Добавлена зависимость `rfd 0.18` (default-features = false; на Windows — windows-sys, чистый Rust). Диалог вызывается в отдельном потоке (`std::thread::spawn`, `rfd::FileDialog::pick_folder()`), результат кладётся в `Arc<Mutex<Option<(PickKind, PathBuf)>>>`, тикер (`cx.spawn_in` + `update_in`) подставляет путь в нужное место.
- «Настройки» → «Папка скачивания по умолчанию»: рядом с полем кнопка **«Обзор…»** → выбранный путь попадает в поле (сохраняется по «Сохранить»).
- Строка добавления: поле «Папка назначения» заменено на кнопку **«Другая папка…»** (открывает выбор папки для этой загрузки; выбранный путь показывается рядом как «→ D:\…» с кнопкой «×» — сброс на папку по умолчанию). Подсказка обновлена.
- Собрано, GUI перезапущен (PID 52712); сам диалог визуально не проверялся (открывает Автор).

## 28.12.2026 — приложение переименовано в Yadirust (сессия 7, доп. 6)
- Название: **Yadirust** (решение автора). GUI-бинарь `yadirust.exe` ([[bin]] в yd-app), MCP — `yadirust-mcp.exe` (serverInfo `yadirust-mcp`), CLI `yd` без изменений.
- Обновлены строки: заголовок окна (`TitlebarOptions { title: "Yadirust" }`) и шапка GUI, сообщения об ошибках, `yd status` («Yadirust 0.1.0 (API v1)»), справка/ошибки CLI и MCP, инструкции MCP, User-Agent (`Yadirust/0.1.0`) в API-клиентах и имя OAuth-устройства, README (заголовок), REQUIREMENTS/PLAN (вопрос названия закрыт).
- Каталог данных оставлен `%APPDATA%\YaDiskRust` (state.db, control.json, logs) — настройки и задачи не потерялись.
- Сборка `cargo build -p yd-app -p yd-cli -p yd-mcp` чистая; новый GUI запущен, `yd status` → «Yadirust 0.1.0 (API v1)».

## 28.12.2026 — «Настройки» (тема + папка по умолчанию) и подвижный разделитель панелей (сессия 7, доп. 5)
- Кнопка «Тёмная/Светлая тема» в шапке заменена на «Настройки» → оверлей-окно по центру (затемнённый фон, клик по фону/«Закрыть» — закрыть): секция «Тема оформления» (кнопки «Светлая»/«Тёмная», подпись «сейчас: …») и секция «Папка скачивания по умолчанию» (Input с полным путём + «Сохранить» → `PATCH /api/v1/settings`, ниже «Сейчас: …»). Из строки добавления убраны кнопка «Запомнить как папку» и её подсказка заменена на «сменить — в Настройках»; поле «Папка назначения» для конкретной задачи осталось.
- Граница между списком задач и деталью — `h_resizable("main-split")` + `resizable_panel()` (gpui-component/gpui-base `ResizableState`): тянется мышью, ширина списка 240–680 px (старт 360), деталь занимает остальное; списку/детали — `w_full/min_w_0/overflow_hidden`, тексты с truncate, так что вёрстка адаптируется под ширину.
- Пересобрано и запущено (PID 38936); `yd status`/`yd connection` отвечают; тема между запусками по-прежнему не сохраняется (не просили).

## 28.12.2026 — поле «Другая папка» переименовано и объяснено (сессия 7, доп. 4)
- Автор: назначение поля «Другая папка» неочевидно. Теперь: placeholder «Папка назначения (необязательно)», кнопка «Запомнить как папку» (была «Папкой по умолчанию»), под строкой добавления — постоянная подсказка: «Куда скачивать: если «Папка назначения» пустая — файлы пойдут в папку по умолчанию (<путь>). Впишите в поле другой путь, чтобы скачать в него; кнопка «Запомнить как папку» сделает этот путь папкой по умолчанию.» Сообщения об ошибке/успехе обновлены.
- GUI пересобран и перезапущен (PID 51432).

## 28.12.2026 — плашка «Подключение к ЯД»: короче, страна кодом, IP скрыт (сессия 7, доп. 3)
- По просьбе автора: «Подключение к ЯД: RU — Moscow · PJSC Rostelecom» (вместо «Яндекс видит: Russian Federation (RU) — …»); страна кодом (`country_code`), IP по умолчанию скрыт. `ConnectionInfo::short_ru()` / `summary_ru()` (IP не включают), сводка проверяет что IP не попал.
- GUI: ПКМ по плашке подключения → контекстное меню (gpui-component `ContextMenuExt` + `PopupMenuItem`) с пунктом «Показать IP»/«Скрыть IP»; при показе в строку добавляется « · IP 203.0.113.10» (состояние — `Rc<Cell<bool>>`, применяется на ближайшем тике 250 мс).
- CLI: `yd status` → «Подключение к ЯД: RU — Moscow · PJSC Rostelecom»; `yd connection` → сводка + IP/страна/город/провайдер (IP отдельной строкой). Тесты netcheck обновлены (17 юнит в yd-api).
- Живая проверка (новый GUI PID 36228): `yd status` → «Подключение к ЯД: RU — Moscow · PJSC Rostelecom»; `yd connection` → IP 203.0.113.10, RU, Moscow, PJSC Rostelecom.

## 28.12.2026 — подключение: только «глазами Яндекса» (сессия 7, доп. 2)
- Просьба автора: оставить только информацию по Яндексу, общий интернет не показывать.
- `yd-api::netcheck` переделан: `connection_info()` = `yandex_client_ip()` (эндпоинт Яндекса, Origin/Referer) + `geo_of_ip()` (`ipwho.is/<ip>`) только для этого IP; поля `yandex_*` и `yandex_differs()` убраны, `ConnectionInfo` теперь описывает вид Яндекса; `summary_ru()` → «Страна (Код) — город · IP · провайдер» (при недоступном гео — только IP).
- GUI: шапка — «Яндекс видит: Russian Federation (RU) — Moscow · 203.0.113.10 · PJSC Rostelecom» (без жёлтой подсветки — она была для сравнения маршрутов). CLI: `yd status` → «Яндекс видит: …», `yd connection` → сводка + IP/страна/город/провайдер. MCP-описания обновлены. Тесты netcheck обновлены (17 юнит + 2 wiremock в yd-api).
- Живая проверка (новый GUI PID 52304): «Яндекс видит: Russian Federation (RU) — Moscow · 203.0.113.10 · PJSC Rostelecom».

## 28.12.2026 — определение раздельной маршрутизации VPN («Яндекс напрямую») (сессия 7, доп.)
- Вопрос автора: увидит ли программа, если в VPN-клиенте Яндекс пущен напрямую, а остальное — через VPN. Раньше — нет (показывался только выход ipwho.is). Найден и проверен эндпоинт Яндекса: `https://ipv4-internet.yandex.net/api/v0/ip` — отдаёт IP клиента в JSON-строке; без заголовков Origin/Referer отвечает `"127.0.0.1"`, с `Origin: https://yandex.ru` + `Referer: https://yandex.ru/internet/` — реальный IP.
- `yd-api::netcheck`: `DiskClient::yandex_client_ip()`, `geo_of_ip(ip)`; `ConnectionInfo` дополнен полями `yandex_ip/yandex_country/yandex_country_code/yandex_city/yandex_org` (serde default), методами `yandex_differs()` и `summary_ru()` (при разных IP: «Яндекс напрямую: Russian Federation (RU) · 203.0.113.10 · PJSC Rostelecom | интернет (VPN): Germany (DE) — Frankfurt am Main · 198.51.100.7 · NetCrafters OU»); `connection_info()` теперь делает вторую проверку и гео для яндекс-IP.
- GUI: плашка в шапке показывает `summary_ru()`, при раздельной маршрутизации — жёлтым (`#d99a1c`), `max_w(640)`+truncate. CLI: `yd connection` печатает разбор по обоим маршрутам и вывод, `yd status` — summary. MCP-описания обновлены.
- Тесты: yd-api +7 юнит (parse_ip_reply, summary same/split/unchecked) и +2 wiremock (`tests/netcheck.rs`: заголовки Origin/Referer и разбор ответа; 503 → ApiError). Всего в yd-api — 24.
- Живая проверка (новый GUI PID 42008, у автора VPN с правилом «Яндекс напрямую»): `yd connection` → «Яндекс напрямую: Russian Federation (RU) · 203.0.113.10 · PJSC Rostelecom | интернет (VPN): Germany (DE) — Frankfurt am Main, 198.51.100.7 · NetCrafters OU», вывод «раздельная маршрутизация VPN». Старый GUI (PID 7388) остановлен.

## 28.12.2026 — GUI (yd-app) на gpui-kit и живая проверка end-to-end (сессия 7)
- `crates/yd-app/src/main.rs` (~800 строк): окно «мастер-деталь» по макету C: шапка (название, плашка подключения — клик = перепроверить, кнопка темы `Theme::change(Light/Dark)`), строка добавления (Input ссылки, Input «другая папка», Checkbox «проверять хэш», кнопки «Скачать», «Папкой по умолчанию»), мастер-колонка со списком задач (статус-цвет, прогресс Progress, счётчики), деталь (статус, папка, прогресс, ошибка, кнопки Пауза/Продолжить/Отменить/Проверить хэши/Удалить по статусу, список файлов до 400 строк), баннер сообщений. Обновление 4 раза/с через `cx.spawn` + `background_executor().timer`; асинхронные действия — через собственный tokio-runtime (2 воркера), результат — через `Arc<Mutex<..>>` в UI-тик; контрольный HTTP-API поднимается при старте GUI в фоне (`yadisk.exe` владелец control.json).
- Живые проверки (GUI реально запущен `target/debug/yadisk.exe`): процесс жив, `%APPDATA%\YaDiskRust\control.json` создан; `yd status` → «Подключение: Germany (DE) — Frankfurt am Main, 198.51.100.7 | NetCrafters OU» (у автора сейчас VPN — видно!); `yd download https://cloud.mail.ru/public/1111/AbCdEfGhIj --dest …` → задача прошла `обход ссылки → качается → готово`, файл `Порядок/документ_пример_2026.docx` 86527 байт скачан с живого Mail.ru и прошёл проверку хэша «mrCloud»; `yadisk-mcp` (stdio) при запущенном GUI: `yd_get_status` вернул connection+status, `yd_list_tasks` — реальную задачу, `yd_get_connection` — IP/страна/провайдер. Тестовая задача удалена из списка.
- Не проверено: как выглядит окно (нет скриншота — смотреть автору), системный диалог выбора папки «Обзор…» (rfd) не сделан, тема не сохраняется между запусками, скорость/ETA в UI нет.
- Сборка: `cargo build -p yd-app` 1м30с (gpui-kit пересобран), `yd-app` без предупреждений.

## 28.12.2026 — Облако Mail.ru: скачивание по публичной ссылке (сессия 6)
- Решение автора: скачивание на Mail.ru делаем, выгрузку не делаем.
- Формат API v2 проверен на живом сервисе (curl): листинг папки, мета файла/папки, диспетчер `weblink_get`, скачивание через 301 на подписанный URL, **Range 206 работает**, `tokens/download` → 403 (не нужен), формула хэша «mrCloud» подтверждена на реальном файле (86527 байт): SHA1("mrCloud"+данные+размер) == hash из листинга.
- `yd-api`: новый модуль `mailru.rs` (`MailRuClient`: `meta`, `list_folder`, `weblink_get_base`, `file_url`; UTF-8 percent-encoding weblink; разбор конверта `{status, body}`; ошибки not_exists/invalid → `ApiError::Api`); в `link.rs` — `PublicSource` + `detect_public_link` (Яндекс либо cloud.mail.ru/public/…, включая вложенные пути/кириллицу/голый weblink); юнит- и wiremock-тесты (4).
- `yd-core`: `HashAlgo::MrCloud`, `FileEntry.mrcloud_hash` (serde default), `best_hash` → sha256 → md5 → mrcloud.
- `yd-engine`: `Hasher::MrCloud` (инкрементально, короткий путь <21 байта), `RemoteFile.mrcloud_hash`, `scan_mailru` (BFS, пагинация count, дедупликация имён), провайдер определяется по ссылке задачи в координаторе и в `download_one`; ссылка на файл — через диспетчер Mail.ru на каждую попытку; `Engine::with_clients` (для моков) + `mailru()`. Зависимость `sha1 = 0.11`.
- Тесты (5 интеграционных на mock от Mail.ru: дерево 4 файла/2 папки + пагинация по 2 + verify-only после порчи и починки; одиночный файл; докачка `.part` → `Range: bytes=150000-`; порча хэша → Failed и 503×2 → ретраи; 404 `not_exists` без попыток скачивания). Итого по workspace — 59 тестов, все зелёные.
- Документация: TASKS/PLAN/REQUIREMENTS, `docs/analysis-mailru-cloud.md` (добавлен раздел «Проверено на живом сервисе» и решение).

## 28.12.2026 (ночь, продолжение) — yd-cli и yd-mcp (сессия 5)
- `yd-cli` (`crates/yd-cli/src/main.rs`): все команды через `ControlClient` — `status` (с блоком подключения), `list`, `task <id> [--failed]`, `download <url> [--dest DIR] [--concurrency N] [--no-verify]` (печатает task_id), `pause/resume/cancel/verify/remove <id>`, `settings [--default-dest DIR] [--concurrency N]`, `connection`, `upload` (заглушка). `--control-file` глобально. Проверено: `yd --help`, ошибка при закрытом приложении («Запущено ли yadisk.exe?»).
- `yd-mcp` (`crates/yd-mcp/src/main.rs`, rmcp 3.17): stdio-сервер, `#[tool_router]` + `#[tool_handler]`, serverInfo `yadisk-mcp 0.1.0`. 14 инструментов: `yd_get_status` (+connection), `yd_list_tasks`, `yd_get_task` (`only_failed`), `yd_add_download`, `yd_add_upload`, `yd_pause_task`, `yd_resume_task`, `yd_cancel_task`, `yd_verify_task`, `yd_remove_task`, `yd_get_account` и `yd_list_remote` (пока ошибка «этап 9»), `yd_get_settings`, `yd_get_connection`. Проверено вручную JSON-RPC по stdio (скрипт в scratch `mcp_test.py`): initialize (protocol 2025-06-18) OK, tools/list → 14 имён, tools/call при закрытом приложении → ошибка `not_running` с путём к control.json. End-to-end с Hermes — после GUI.
- Заметки для GUI (`yd-app`, следующий шаг): `gpui_kit::open_window` сам оборачивает вью в `base::Root`; `gpui-component`: `Button::new(id).label(..).on_click(|ev, window, cx| ..)`, `Checkbox::new(id).checked(bool).label(..).on_click(|&bool, window, cx| ..)`, `Input::new(&entity_input_state)`; `InputState` = `gpui_base::input::InputState` (`InputState::new(window, cx)`, `value()` → SharedString); тема: `Theme::change(ThemeMode::Dark/Light, Some(window), cx)`, `Theme::global(cx).mode`, цвета `cx.theme().colors.background/foreground/border/primary...`; `Progress::new("id").value(0..100)`; `use gpui_kit::component::{button::*, input::*, checkbox::*, label::Label, ActiveTheme}`. Окно GUI в эту сессию НЕ открывалось (у автора мог идти рендер; и он сам проверит утром).
- Тесты: `cargo test -p yd-core -p yd-api -p yd-service` зелёные; `cargo build -p yd-mcp`, `cargo check -p yd-cli` без предупреждений.

## 28.12.2026 (ночь) — этап 6: yd-service + идеи автора (сессия 5)
- `yd-service`: `AppService` (store + engine + настройки, `recover_on_startup` при старте, `with_options(api_base)` для тестов), контрольный HTTP-сервер (`server.rs`): axum на 127.0.0.1:0, constant-time Bearer-проверка, `control.json` пишется при старте и удаляется при остановке (`ControlServer::stop`/Drop), маршруты: `/api/v1/status`, `/api/v1/tasks`, `/api/v1/tasks/{id}` (`?only_failed`), `/api/v1/tasks/{id}/{pause|resume|cancel|verify}`, `DELETE /api/v1/tasks/{id}`, `POST /api/v1/downloads`, `POST /api/v1/uploads` (501), `GET/PATCH /api/v1/settings`, `GET /api/v1/connection`; ошибки в конверте `{error:{code,message}}`; `ControlClient` дополнен `get_settings/patch_settings/connection_info`.
- Папка скачивания: `AppSettings.default_dest_dir: Option<PathBuf>` (+ `default_download_dir()` = «Загрузки\YaDiskRust»), `CreateDownloadRequest.dest_dir: Option<PathBuf>` (None → по умолчанию), `SettingsPatch`; настройки сохраняются в Store (`app_settings`).
- Идея «статус подключения/VPN»: `yd-api::netcheck` — `DiskClient::connection_info()` (ipwho.is, тем же клиентом/маршрутом; ip/country/country_code/city/region/org), юнит-тесты разбора; отдаётся `GET /api/v1/connection`.
- Ответ на вопрос про публичную ссылку: да — `PUT /v1/disk/resources/publish?path=` → `Link` → `GET href` → `public_url`/`public_key`; отмена — `PUT /v1/disk/resources/unpublish?path=` (в этап 10).
- Анализ Mail.ru Cloud: `docs/analysis-mailru-cloud.md` (публичное скачивание реально; выгрузка — неофициальный веб-API с cookie+CSRF, 2FA; хэш «mrCloud»; рекомендация — в v1 не делать).
- Тесты: yd-service — 3 юнит + 2 интеграционных (auth 401/200, скачивание через API в папку по умолчанию и в явную папку, settings PATCH/GET, verify, remove, 404/501/400/401); yd-api +2 (netcheck); итого по workspace 40 тестов (yd-core 10, yd-api 11? см. прогон: yd-core 9+?..). Точные числа — в выводе `cargo test --workspace`.
- Не проверено: реальный ipwho.is из этой сети; живой Яндекс.Диск.

## 28.12.2026 — движок загрузки: этапы 2–5 (сессия 4)
- Реализован `yd-engine` (загрузка по публичной ссылке) с упором на большие объёмы (2 ТБ+):
  - `download.rs`: рекурсивный обход публичной папки (BFS, пагинация limit/offset по 1000, санитизация имён, защита от коллизий), пул воркеров (concurrency из задачи или конфига, по умолчанию 16), очередь отсортирована по размеру (крупные первыми), Range-докачка из `.part`, буфер записи 512 КБ, инкрементальный SHA-256/MD5 по ходу качания (докачка дохеширует только префикс `.part`), свежий download href на каждую попытку, ретраи с экспоненциальным backoff на 401/403/410 (протухшая ссылка), 429 (Retry-After), 5xx и сетевые обрывы, 404 — без ретраев, пересинхронизация счётчиков с `.part` после обрыва, 416/200-на-Range обработаны, проверка размера и хэша перед rename.
  - `verify.rs`: `Hasher` (инкрементальный), `hash_file`, `verify_entry`, verify-only воркер (пересчёт хэшей без сети, Mismatch/Missing с причиной).
  - `engine.rs`: реестр задач в памяти (атомарные счётчики, `FileSlot`), команды StartDownload/Resume/Pause/Cancel/VerifyOnly/Remove, координаторы загрузки и проверки, тикер 4/с (события `Progress`, `flush_dirty` только «грязных» и in-flight файлов, сводка задачи в redb раз в секунду), `finish` с проверкой владения (Remove не даёт задаче воскреснуть), `recover_on_startup` (активные → Paused), `snapshot_task/snapshot_files/status_of`, отмена с удалением `.part` при `keep_part_on_cancel=false`.
  - `yd-core`: `Store::upsert_files` (батч-обновление) и `clear_files`, тест.
  - `yd-api`: `DiskClient::download_start(href, offset)` (Range), таймауты/pool настроек HTTP-клиента.
- Тесты: 13 интеграционных на локальном mock-сервере (axum, Range/503/403/задержки/порча байта/медленная отдача): дерево с пагинацией, одиночный файл без path, докачка из `.part` (Range `bytes=150000-`), пауза/возобновление, лимит параллельности (4), ретраи (403→503→503→200), несовпадение хэша, verify-only, восстановление после «падения», отмена без `.part`, удаление задачи, 404 без ретраев, 1500 файлов за 688 мс. Плюс 7 юнит-тестов движка.
- Итог: `cargo test` по workspace — 37 тестов зелёные (yd-core 8, yd-api 8, yd-engine 7+13, yd-service 1).
- Коммит: см. git log.

## 28.12.2026 — утверждение макета и архитектуры (сессия 3)
- Автор утвердил: вариант C «Мастер-деталь» + тёмная тема в цветах B; модель процессов (GUI владеет движком + loopback API + MCP stdio-мост); хранение токена в Windows Credential Manager (keyring); приложение OAuth зарегистрирует позже (сначала ручной ввод токена).
- Эскиз C обновлён: тёмная тема (палитра B: `#141518`/`#1b1d22`/`#ffdb4d`), переключатель «Тёмная/Светлая» в шапке (синхронизирован на всех экранах C), перекрашивание полосы детали по состоянию выбранной задачи в обеих темах. Проверено в браузере (1280×900): выбор задач в светлой/тёмной темах, переключение темы, вкладки «На Диск»/«Аккаунт» в тёмной теме.
- Найден и исправлен баг: выбор задачи в C передавал в `paintDetail` сам `.vc` (исключение при `querySelector('.vc')`), из-за чего не обновлялись цвет полосы и текст кнопки паузы.
- Документы обновлены (PLAN §7, REQUIREMENTS, TASKS); A и B в эскизе оставлены без изменений для сравнения.
- Следующий этап по плану — движок загрузки (этапы 3–4): Range-докачка, `.part`, потоки, верификация, пул 16 воркеров.

## 28.12.2026 — ответы на вопросы, исследования, эскизы (сессия 2)
- Автор подтвердил: GUI-стек `gpui-kit 1.1`; следующий шаг — эскизы интерфейса.
- По процессам/OAuth/хранилищу токена попросил изучить глубже; исследования и рекомендации записаны в PLAN.md §7 (MCP stdio-мост ↔ loopback API GUI; регистрация приложения «Для доступа к API или отладки» на oauth.yandex.ru, Redirect URI `https://oauth.yandex.ru/verification_code`, доступ «Доступ к Диску»; токен — keyring 4.2 / Windows Credential Manager). Ждёт подтверждения.
- Сделаны эскизы интерфейса: `sketches/index.html` — 3 варианта в одном файле (A «Плотный список», B «Тёмные карточки», C «Мастер-деталь»), описание — `sketches/README.md`. Проверено в браузере (1280×900 и 820×900): вёрстка без горизонтальной прокрутки, работают вкладки вариантов, экраны «Загрузки/На Диск/Аккаунт», добавление ссылки, пауза/продолжить, отмена, проверка хэшей, выбор задачи в C. Открыто в панели предпросмотра Hermes.
- Ждёт утверждения автором.

## 28.12.2026 — исследование и каркас (сессия 1)
- Прочитан IDEA.md; требования уточнены сообщением автора (7 фич + вопрос про CLI + эскизы на утверждение).
- Проверено окружение: rustc/cargo 1.100.0, `x86_64-pc-windows-msvc`; папка не была git-репозиторием.
- Исследовано (crates.io, docs.rs, сайт API Яндекса):
  - `gpui-kit 1.1.0` — фасад: официальный GPUI (снимок Zed `gpui-pre 0.3.16`) + `gpui-component` + ассеты; выбран для GUI. Альтернативы: `gpui 0.3.0` напрямую, `gpui-ce`, `open-gpui`.
  - `rmcp 3.17.0` (features: server, transport-io, macros, schemars) — MCP stdio.
  - `reqwest 0.13.5` (features json, stream, rustls), `tokio 1.55.1`, `axum 0.8.9`, `clap 4.6.10`, `md-5 0.11`, `sha2 0.11`, `wiremock 0.6.5`.
  - Хранилище: выбран `redb 5` (чистый Rust) вместо `rusqlite`/SQLite — Автор потребовал «никакого C».
  - REST API Диска: public resources meta (пагинация limit/offset), public download href; upload href → PUT; download href ограничен по времени; OAuth device flow («код подтверждения», `verification_url`).
  - Python-прототип StealthBadger747/YandexDiskDownloader: пул воркеров на файл, `.part`, Range-докачка, verify md5/sha256, рекурсия, verify-only.
- Написаны PLAN.md, REQUIREMENTS.md, TASKS.md, PROGRESS.md, README.md, каркас workspace.
- Автор: Redgitor Petrov; лицензия GPL-3.0 (LICENSE, gnu.org/licenses/gpl-3.0.txt).
- Проверено: `cargo check` и `cargo test` для yd-core/yd-api/yd-engine/yd-service/yd-mcp/yd-cli — зелёные, 20 тестов (Store redb roundtrip, разбор ссылок, wiremock-тесты API, хэши, control.json).
- Проверено: `cargo check -p yd-app` — gpui-kit 1.1 собирается на этой машине (1m24s, предупреждения только про ещё не использованные зависимости-заглушки).

## Не проверено
- GUI-окно GPUI на этой машине ещё не запускалось (только `cargo check`; окно не открывал, чтобы не мешать рендеру в Premiere).
- Реальные запросы к API Яндекс.Диска не выполнялись.
- MCP-сервер с реальным клиентом не проверялся.
- OAuth device flow не проверялся; client_id не получен.
- Эскизы — только HTML-макет, в GPUI ещё не переносились; в панели предпросмотра Hermes подтверждена загрузка файла чтением (title/текст), визуально в панели не проверялось (в браузере — проверено).
- Движок: тесты только на локальном моке; реальные ссылки Яндекс.Диска и файлы гигабайтных размеров не проверялись; выгрузка на Диск (upload) не реализована.