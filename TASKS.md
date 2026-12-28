# TASKS.md — мелкие задачи с критериями готовности

Отметка [x] ставится только по критерию «готово когда».

## 0. Каркас
- [x] git init, .gitignore, workspace Cargo.toml — готово когда `git status` работает, `cargo check --workspace` проходит.
- [x] PLAN.md, REQUIREMENTS.md, TASKS.md, PROGRESS.md, README.md — готово когда файлы есть и согласованы между собой.
- [x] Крейты-заготовки yd-core, yd-api, yd-engine, yd-service, yd-mcp, yd-cli, yd-app — готово когда каждый собирается.
- [x] Первый коммит — готово когда `git log` показывает коммит.

## 1. Эскизы интерфейса
- [x] 2–3 HTML-варианта макета — утверждён вариант C «Мастер-деталь» + тёмная тема в цветах B (переключатель в шапке), `sketches/index.html`.

## 2. yd-api: публичные ссылки
- [x] Разбор ссылок (disk.yandex.ru/d, yadi.sk/d, disk.yandex.com/d) → public_key — готово когда тесты на 4 формата проходят.
- [x] `public_meta` с пагинацией — готово (пагинация 2 страницы проверена в тесте движка `folder_tree_downloads_recursively_with_pagination_and_hash`, лимит страницы мока 2).
- [x] `public_download_href` — готово (wiremock: href + 404/429; 403 протухшей ссылки — в тесте ретраев).

## 3. yd-engine: базовый загрузчик
- [x] Скачивание одного файла в `.part` + Range-докачка — готово (тест `resume_from_part_uses_range_and_verifies`: Range `bytes=150000-`, скачано ровно 250 КБ, файл совпал побайтно).
- [x] Верификация SHA-256/MD5 + переименование `.part` — готово (инкрементальный хэш по ходу качания + дохеширование префикса `.part`; тест `hash_mismatch_fails_file_and_task`).
- [x] Свежий download href на каждую попытку/докачку — готово (тест `retries_on_503_and_expired_href`: 403 → новый href → 503×2 → 200).

## 4. yd-engine: очередь и рекурсия
- [x] Рекурсивный обход публичной папки, дерево на диске — готово (тест `folder_tree_...`: папки/файлы, пагинация, санитизация имён; пустые папки на диск не создаются).
- [x] Пул воркеров 16 (настройка) — готово (тест `concurrency_limits_parallel_downloads`: 12 файлов, лимит 4 → пик 4, параллельно).
- [x] Пауза/возобновление/отмена задачи — готово (тесты `pause_and_resume_continues_from_part`, `cancel_without_keep_part_removes_part_file`, `remove_task_...`).
- [x] Ретраи с backoff на 429/5xx — готово (тест с двумя 503 и успехом; 429 обрабатывается той же веткой с Retry-After; 404 без ретраев — тест `non_retryable_404...`).
- [x] Verify-only — готово (тест `verify_only_detects_mismatch_and_missing`: порченый/удалённый файл, потом восстановили → Completed; сеть не используется).

## 5. Хранение
- [x] Хранилище redb (таблицы tasks/task_files/settings) и Store — готово когда roundtrip Task+FileEntry тест проходит.
- [x] Восстановление после перезапуска (Running → Paused, докачка) — готово (тест `recover_on_startup_marks_active_paused_and_resumes_from_part`: Range с фактического размера `.part`).

## 6. yd-service
- [x] Control-сервер (loopback, Bearer) + `control.json` — готово (axum на 127.0.0.1:0, constant-time сверка Bearer, `control.json` удаляется при остановке; тест `auth_required_and_status_ok`: без токена/с неверным — 401 с конвертом ошибки, через `ControlClient::discover` — 200).
- [x] ControlClient + DTO — готово (тест `client_download_default_folder_and_settings`: создаёт загрузку, читает статус/список/детали, verify, удаление, ошибки 404/501/400/401).
- [x] AppService связывает store+engine — готово (`cargo test -p yd-service` зелёный: 3 юнит + 2 интеграционных; настройки хранятся в Store и перечитываются после переоткрытия).
- [x] Папка скачивания: папка по умолчанию в настройках (`default_dest_dir`, по умолчанию `Загрузки\yadirust`) + выбор другой папки на задачу (`dest_dir: None` → папка по умолчанию) — готово (тест: оба варианта, `PATCH /api/v1/settings`; в GUI осталось добавить кнопку «Обзор…»). 
- [x] Показ подключения — только «глазами Яндекса» (решение автора 28.12.2026: общий интернет не показывать): `yd-api::netcheck::connection_info()` = IP с эндпоинта Яндекса `ipv4-internet.yandex.net/api/v0/ip` (с Origin/Referer, иначе `"127.0.0.1"`) + гео по этому IP (`ipwho.is/<ip>`: страна, город, провайдер); `ConnectionInfo::summary_ru()`; `GET /api/v1/connection`; GUI — плашка «Подключение к ЯД: RU — Moscow · PJSC Rostelecom» в шапке (страна кодом, IP скрыт; ПКМ → «Показать IP»/«Скрыть IP»); CLI — `yd status` (сводка), `yd connection` (сводка + IP/страна/город/провайдер). Проверено живьём на VPN автора (Яндекс идёт напрямую через Ростелеком, хотя остальной трафик — через немецкий выход).
- [x] Анализ облака Mail.ru — готово: отчёт `docs/analysis-mailru-cloud.md` (только анализ, код не писали).

## 7–8. GUI (yd-app)
- [~] Окно по утверждённому макету — GUI написан (`crates/yd-app/src/main.rs`: шапка с подключением и темой, строка добавления ссылки, мастер-деталь: список задач + детали + файлы, действия pause/resume/cancel/verify/remove, баннер сообщений, тикер 4/с). `cargo build -p yd-app` чистый; запуск `yadisk.exe` прошёл без ошибок (процесс жив, контрольный API поднялся, `yd status`/MCP ответили) — визуально окно (скриншот) не проверялось, это за автором.
- [x] Выбор папки в GUI: системный диалог выбора папки (`rfd 0.18`): «Настройки» → «Обзор…» для папки по умолчанию; в строке добавления — кнопка «Другая папка…» для отдельной загрузки (выбранный путь показывается с «×»-сбросом). Проверено сборкой/запуском; диалог — за автором.
- [ ] Форма новой загрузки + список задач + прогресс — готово когда реальная ссылка скачивается из GUI.
- [ ] Управление (пауза/продолжить/отмена/удалить/проверить) — готово когда каждая кнопка работает на реальной задаче.

## 9–10. Аккаунт и загрузка на Диск
- [x] Ручной ввод токена (в «Настройках» GUI / `yd login <токен>`; проверка `GET /v1/disk`, хранение в диспетчере учётных данных Windows через `keyring 4.2`) — готово (тест `account_token_flow_and_remote_listing`: верный/неверный токен, лимиты, logout; с реальным токеном — за автором).
- [x] Инфо об аккаунте и список своего диска: контрольный API `/api/v1/account`, `/account/token`, `/remote`; CLI `yd account/login/logout/remote`; MCP `yd_get_account`/`yd_list_remote` — готово.
- [ ] Device flow (после регистрации приложения OAuth) — готово когда вход по 7-значному коду выдаёт токен.
- [~] Загрузка файла и папки на свой диск — бэкенд готов: движок (`upload.rs`: рекурсивный обход папок, `create_folder`, свежий `upload_href` + `PUT` потоком с прогрессом, ретраи, `overwrite=false` → `Skipped`, пауза/продолжение), `POST /api/v1/uploads`, `yd upload <пути> --dest <папка> [--overwrite]`, MCP `yd_add_upload`; проверено на mock (`tests/upload.rs` 5 тестов + `control_api::upload_file_via_control_api`). Осталось: живая проверка с реальным токеном (файл в веб-интерфейсе Диска) и GUI-форма выгрузки (нужен макет).
- [ ] Публичная ссылка после выгрузки: `PUT /v1/disk/resources/publish?path=` → `Link` → `GET href` → `public_url`/`public_key`; отмена — `PUT /v1/disk/resources/unpublish?path=` — готово когда после загрузки из GUI можно скопировать ссылку и она открывается в браузере.

## 11. MCP
- [~] `yadirust-mcp` stdio со всеми инструментами v1 — сервер реализован (rmcp 3.17: 14 инструментов; `yd_get_account`/`yd_list_remote` теперь рабочие через аккаунт; `yd_add_upload` рабочий (этап 10: выгрузка на Диск)). Рукопожатие, `tools/list`, `yd_get_status`/`yd_list_tasks`/`yd_get_connection` проверены по stdio на запущенном GUI; end-to-end `yd_add_download`→`yd_get_task` через сам MCP — проверить при подключении к Hermes.

## 12. Финал
- [x] (опц.) тонкий `yd-cli` — готово: `yd` (clap) через `ControlClient`: status/list/task/download/pause/resume/cancel/verify/remove/settings/connection; `yd --help` и понятная ошибка при закрытом приложении проверены.
- [ ] Release-сборка `yadisk.exe` + `yadisk-mcp.exe`, иконка, README — готово когда бинари запускаются вне каталога сборки.

## Облако Mail.ru — только скачивание (решение автора, 28.12.2026)
- [x] Клиент публичного API v2 (`yd-api::mailru`): мета (`/api/v2/file?weblink=`), листинг папки (`/api/v2/folder?weblink=&offset=&limit=`), диспетчер хранилища (`/api/v2/dispatcher?api=2`), ссылка на файл `<weblink_get>/<weblink>` (UTF-8 percent-encoding); ошибки (`not_exists`/`invalid`) → `ApiError::Api` — готово (wiremock-тесты; формат проверен на живом сервисе 28.12.2026: листинг, скачивание, 301→206 Range, хэш).
- [x] Распознавание ссылок: `detect_public_link` → `Yandex | MailRu` (cloud.mail.ru/public/… с вложенными путями и кириллицей, «голый» weblink) — готово (юнит-тесты).
- [x] Хэш «mrCloud» в движке (`Hasher::MrCloud`, `HashAlgo::MrCloud`, `FileEntry.mrcloud_hash`): SHA1("mrCloud"+данные+размер), для <21 байт — hex с нулями до 20; проверка при скачивании и verify-only, докачка дохеширует префикс — готово (эталон `F76ACEA3…` и формула подтверждены на реальном файле Mail.ru).
- [x] Обход и скачивание в движке (`scan_mailru`, выбор провайдера по URL задачи, ссылки через диспетчер на каждую попытку, Range-докачка, ретраи 503) — готово (5 интеграционных тестов на mock: дерево+пагинация+verify-only, одиночный файл, докачка с `.part` Range bytes=150000-, порча хэша + 503-ретраи, 404 без ретраев).
- [x] Отказ от выгрузки на Mail.ru (решение автора): в плане не реализуем.