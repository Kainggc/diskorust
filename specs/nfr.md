# Нефункциональные требования: масштаб, безопасность, надёжность, ограничения

ID: **N-1…**.

## Масштаб и производительность

- **N-1. Целевой объём.** Задачи на 2 ТБ и сотни тысяч файлов: список задач и окно файлов должны открываться без фризов, память не растёт с числом файлов в задаче (читается только окно), обход ссылки и очередь не деградируют квадратично.
  Проверка: `many_files_download_fast_and_persist`; архитектурные меры — ниже.
- **N-2. Хранение без полных сканов.** Файлы задачи читаются/заменяются/удаляются диапазоном ключей (`task_id:…`), постранично (`files_page`/`files_count`); `TaskDetail` — окно `offset/limit`, GUI — окно 400 (+400 до 4000).
  Проверка: `files_page_and_count`, `task_detail_page_returns_window_and_total`, `DETAIL_WINDOW`.
- **N-3. UI-поток не ждёт диск.** Снимки для GUI строятся в фоновом `snapshot_loop` по событиям движка; тяжёлые записи redb и хэши выполняются в `spawn_blocking`/воркерах; файлы задач пишутся с `Durability::None` + периодический `flush_dirty`.
  Проверка: код, `many_files_download_fast_and_persist`.
- **N-4. Дерево файлов за O(D+F).** `build_file_rows` не содержит вложенных переборов по папкам.
  Проверка: `util::tests::file_rows_tree_order_depth_and_collapse`.
- **N-5. Только Rust.** Ядро, API, движок, сервис, GUI, CLI, MCP — Rust (redb вместо SQLite, GPUI без Tauri/Electron/Python); C/ASM допустимы только транзитивно в TLS/криптографии.
  Проверка: `Cargo.toml`/`Cargo.lock`.

## Безопасность

- **N-6. Секреты только в хранилище ОС.** OAuth access/refresh-токен, метаданные токена, Client secret и API-ключ Google Диска — в диспетчере учётных данных Windows; в `state.db`/логах/`control.json` их нет; старые копии секрета в базе стираются сжатием базы (S-5, S-9). Портативные файлы данных (`state.db`, `control.json`, `logs\`) наследуют права папки данных (N-26) — owner-only DACL не ставится, чтобы после переустановки Windows база оставалась доступной новому пользователю; сам `state.db` не шифруется (портативность).
  Проверка: `grep oauth_client_secret state.db` = 0, `cmdkey /list`, `settings_api_does_not_leak_oauth_secret`.
- **N-7. Локальный API закрыт.** Только `127.0.0.1`, Bearer на всех маршрутах, constant-time сравнение, без CORS/cookie; `control.json`/`state.db` наследуют права папки данных (N-26), токен локального API не хранится в базе. Локальный API равносилен правам пользователя — доступ к `control.json` не передавать.
  Проверка: `auth_required_and_status_ok`, `token_compare`, `icacls`.
- **N-8. Токен не утекает в сеть и логи.** Токен передаётся только Яндексу в заголовке `Authorization: OAuth …`; запросы по одноразовым `href` (скачивание/загрузка файлов) идут без токена; OAuth device flow — `client_secret` и `refresh_token` в теле POST-формы, не в URL; `verification_url` из ответа device flow проверяется (только `https://oauth.yandex.ru/...`); все адреса API https (Mail.ru — `force_https`). Секреты не пишутся в журнал/вывод. Ошибки OAuth (в тексте ошибки, журнале, `DeviceState.message`) содержат только HTTP-статус, код `error` и отфильтрованный `error_description` (без ссылок, токеноподобных фрагментов и управляющих символов, не длиннее 240 символов); сырое тело ответа не включается — при не-JSON ответе только статус и пометка «тело скрыто», при ошибке разбора успешного JSON только вид ошибки и строка/столбец.
  Проверка: код `client.rs` (`auth`, `download_start`, `upload_put`), `oauth.rs`, `mailru.rs`, `file_url_base_is_upgraded_to_https`.
- **N-9. Файловая безопасность.** Каждый компонент пути с сервера санитизируется (D-6); симлинки не обходятся; скачанные файлы не запускаются и не распаковываются; `open_url` — только `http/https`; команды ОС только `explorer.exe` с путём/URL без shell.
  Проверка: `sanitize_strips_windows_illegal_chars`, код `open_url`/`open_folder`.
- **N-10. Ссылки и SSRF.** Принимаются только хосты Яндекса и `cloud.mail.ru`; сетевые запросы идут на фиксированные https-хосты API; query-параметры экранируются.
  Проверка: `link::tests::*`, `client.rs` (`.query()`).
- **N-11. Обновления без самозамены.** Проверка обновлений — только `GET api.github.com/repos/redgitor/diskorust/releases/latest`; программа не скачивает и не подменяет бинарь сама, пользователь открывает страницу релиза (URL проверяется на http/https). Автопроверка не чаще раза в сутки и отключается настройкой.
  Проверка: `update::tests::*`, `update_check_via_control_api`.
- **N-12. Целостность и версии.** Хэши проверяются по умолчанию; база и настройки имеют версию схемы и защищены от открытия более старой программой (S-3); `state.db` — redb (транзакции).
  Проверка: `schema_version_is_recorded_and_newer_db_is_refused`, `newer_settings_schema_is_refused`.
- **N-13. Зависимости.** В CI — `cargo test --workspace` и `cargo clippy --workspace --all-targets -- -D warnings`. Автоматический аудит CVE (`cargo audit`/`cargo deny`) не настроен — известный пробел.
  Проверка: `.github/workflows/ci.yml`.

## Надёжность

- **N-14. Таймауты и ретраи.** connect 15 с, чтение/молчание потока 60 с (`DEFAULT_READ_TIMEOUT`) — зависший поток обрывается и уходит в ретрай; ретраи с backoff и `Retry-After` (≤ 300 с) на листинг, 429/5xx/сетевых/протухшем href; 404 без ретраев (D-4, D-10). Обход больших ссылок переживает сбой и продолжается с чекпоинта.
  Проверка: `stall_tests::stalled_response_body_times_out`, `retries_on_503_and_expired_href`, `non_retryable_404_…`, `listing_retries_on_503_and_honors_retry_after`, `scan_failure_saves_checkpoint_and_resume_continues_from_offset`.
- **N-15. Восстановление после сбоя.** После перезапуска активные задачи → `Paused`, докачка с `.part` (E-9); итоговый файл появляется только после завершения/проверки; при удалении задачи `.part` не-`Done` удаляются (E-7).
  Проверка: `recover_on_startup_marks_active_paused_and_resumes_from_part`, `remove_task_…`.
- **N-20. Ограничение нагрузки на диск и сервер.** Одновременно активны не больше 2 задач скачивания/выгрузки (остальные в `Queued`, E-12); общий лимит одновременных передач файлов = настройка `concurrency` (по умолчанию 16) на все задачи, поэтому N задач × 128 воркеров не дают N×128 соединений; две задачи в одну папку не пишут один `.part` (блокировка локального пути, D-14).
  Проверка: `global_transfer_limit_shared_across_tasks`, `task_queue_limits_active_tasks`, `same_destination_tasks_do_not_collide`.
- **N-21. Видимые ошибки запуска и паника в release.** В release нет консоли: фатальные ошибки `main` (сервис/БД/права/фоновые потоки) показываются окном `MessageBoxW` «Ошибка запуска Diskorust» с текстом ошибки и подсказкой, а также пишутся в `logs\startup.log` рядом с программой; ошибка контрольного API тоже пишется в `logs\startup.log` (GUI работает дальше). Хук паники (`startup::install_panic_hook`) дописывает в `logs\crash.log` строку с временем, потоком, `файл:строка:колонка` и текстом паники, затем вызывает прежний хук. Переменная `DISKORUST_NO_DIALOG=1` подавляет окна (автотесты/скрипты).
  Проверка: `startup::tests::startup_and_panic_logs_are_written`, сборка release и `cargo check`.

- **N-22. Журнал `logs\diskorust.log`.** GUI инициализирует `tracing-subscriber` (функция `yd-app::startup::init_logging`) с неблокирующим писателем `tracing-appender`: активный файл `logs\diskorust.log` дописывается, при смене локальной даты уходит в архив `logs\diskorust-YYYY-MM-DD.log` (хранится не больше 7 архивов); активный файл от прошлого дня архивируется при старте, за текущий день дописывается. Формат без ANSI: время, уровень, цель, поля; фильтр по умолчанию `warn,diskorust=info,yd_app=info,yd_engine=info,yd_service=info,yd_api=info,yd_core=info`, переменная `RUST_LOG` переопределяет. В журнал не пишутся токены, Client secret, публичные ссылки/URL и имена или содержимое файлов — только id задач, вид действия, статусы, счётчики и текст ошибок без секретов. Panic-хук по-прежнему пишет в `logs\crash.log` (N-21). Guard журнала живёт до конца `main`; второй экземпляр журнал не открывает.
  Проверка: `startup::tests::tracing_writes_to_diskorust_log`, `log_writer_keeps_active_name_and_rotates_by_day`, `log_archives_are_limited_to_seven`.
- **N-23. Длинные пути и регистровые коллизии имён.** Локальные файловые операции движка/ядра/сервиса/GUI используют verbatim-пути Windows (`yd_core::fs_path`, префикс `\\?\`/`\\?\UNC\`), поэтому глубокие деревья и пути >260 символов (скачивание, `.part`, rename, выгрузка, БД/логи/control.json) работают без манифеста longPathAware. Имена компонентов из ссылок обрезаются до 250 единиц UTF-16 с сохранением расширения (`.part` помещается в 255), суффикс коллизии ` (n)` — тоже в пределах лимита. Коллизии путей в задаче сравниваются без учёта регистра на Windows (`File.mp4`/`file.mp4` → `file (1).mp4`). Проверка: `paths::tests::*`, `download::tests::sanitize_truncates_long_name_so_part_fits`, `unique_local_is_case_insensitive_and_keeps_name_limit`.

- **N-24. Зависимости и CI.** Версия Rust закреплена в `rust-toolchain.toml` (`1.100.0`, clippy/rustfmt) и в workflow. В CI (`.github/workflows/ci.yml`) действия закреплены по SHA коммита, `permissions: contents: read`, выполняются `cargo fmt --all -- --check`, `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings` и `cargo deny check`. `cargo-deny` — единые ворота по зависимостям (отдельный `cargo audit` в CI не используется; `.cargo/audit.toml` — опционально локально). `deny.toml` проверяет граф Windows-сборки (`x86_64-pc-windows-msvc`), запрещает неизвестные реестры/git, разрешает только лицензии из белого списка (включая GPL-3.0-only); unmaintained для прямых зависимостей — ошибка. `chrono` убран из прямых зависимостей `yd-app` (заменён на `time`), `zbus` обновлён до 5.19.1 (RUSTSEC-2026-0724). Проверка: `cargo fmt --check`, `cargo clippy ... -D warnings`, `cargo test --workspace`, `cargo deny check`.
- **N-25. Релизная поставка.** `.github/workflows/release.yml` (тег `v*` или `workflow_dispatch` с `tag`) проходит ворота, собирает три exe, генерирует CycloneDX SBOM (`sbom-app.cdx.json`, `sbom-cli.cdx.json`, `sbom-mcp.cdx.json`), опционально подписывает exe (секреты `DISKORUST_SIGN_PFX_BASE64`/`DISKORUST_SIGN_PFX_PASSWORD`; для публичного OSS рекомендуются Azure Trusted Signing или SignPath, см. DEVELOPMENT.md), упаковывает `diskorust-<версия>-win64.zip` (бинари, README, CHANGELOG, LICENSE, docs/mcp-examples.md, SBOM), пишет `SHA256SUMS.txt` (SHA-256 архива и SBOM), создаёт GitHub artifact attestation (`actions/attest-build-provenance`) для архива и `SHA256SUMS.txt`, загружает artifacts и прикрепляет их к GitHub Release. В свойствах всех трёх exe (`winresource` в `build.rs`) — FileDescription, ProductName, CompanyName, LegalCopyright, OriginalFilename, FileVersion/ProductVersion. Проверка: `scripts/sign-release.ps1 -CheckOnly`; `Get-Item ... .VersionInfo`; YAML workflow.


## Ограничения (осознанные)

- **N-16. Синхронизация папок не реализуется** (отложено на после релиза, только отдельные выбранные папки; в CHANGELOG не упоминается).
- **N-17. Mail.ru — только скачивание** по публичной ссылке; выгрузки и аккаунта Mail.ru нет.
- **N-18. Одна копия GUI на папку данных.** `control.json`/`state.db` принадлежат запущенному `diskorust.exe`. Второй экземпляр на ту же папку данных блокируется именованным мьютексом `Local\DiskorustData_<fnv64>` (хеш нормализованного пути папки данных в нижнем регистре; `yd-app::startup::acquire_instance`): показывает окно `MessageBoxW` «Diskorust уже запущен» и выходит, не открывая `state.db` и не перезаписывая `control.json`. Один аккаунт (хранилище ОС) на все копии (S-8).
  Проверка: `startup::tests::single_instance_mutex_is_exclusive_per_data_dir`, `mutex_name_ignores_windows_case`.
- **N-19. Платформа.** Windows 10/11 x64; портативная поставка (`dist/diskorust-<версия>-win64.zip`); GUI в release без консольного окна.

- **N-26. Портативные файлы данных и переустановка Windows.** `state.db`, `control.json` и папка `logs` не получают owner-only DACL: при переустановке Windows SID пользователя меняется, и защищённые DACL старого аккаунта не дали бы открыть базу. `AppService::with_options` не меняет DACL самой `AppPaths.data_dir` (в портативном режиме в ней могут лежать посторонние файлы); новые файлы и `logs` наследуют права папки, `control.json` пишется атомарно с обычными правами (`file_acl::write_atomic_file`), старые owner-only DACL от 0.9.x при запуске возвращаются к наследованию (`file_acl::restore_inherited_acl`: DACL родительской папки + `UNPROTECTED_DACL_SECURITY_INFORMATION`; при доступе после переустановки без предварительного обновления может понадобиться разовый запуск от имени администратора). Доступ к данным определяется правами папки: в личном профиле она закрыта, в общей папке данные видны другим — для изоляции использовать отдельную папку через `DISKORUST_DATA_DIR` и её права. `state.db` не шифруется (портативность); токен OAuth, Client secret и API-ключ Google Диска хранятся в диспетчере учётных данных Windows и после переустановки теряются (нужен повторный вход), база при этом остаётся доступной.
  Проверка: `file_acl::tests::{write_atomic_file_inherits_folder_dacl, restore_inherited_acl_removes_private_dacl}`, `service::tests::{startup_leaves_data_files_inherited_from_folder, old_private_state_db_acl_is_restored_to_inherited}`.

- **N-27. Системный прокси.** `reqwest` собирается с feature `system-proxy` (`hyper-util/client-proxy-system`): HTTP-клиент Яндекса, Mail.ru, проверки подключения и обновлений автоматически берёт системный прокси Windows (реестр Internet Settings) и переменные окружения `HTTP(S)_PROXY`/`NO_PROXY`; за корпоративным прокси работает без отдельной настройки.
  Проверка: `cargo tree -p yd-api -e features` содержит `reqwest feature "system-proxy"` → `hyper-util feature "client-proxy-system"`.

- **N-28. Переполнение арифметики в release.** `[profile.release] overflow-checks = true`: вычитание/сложение смещений, размеров и счётчиков в продакшен-сборке паникует при переполнении вместо тихого переполнения (целостность важнее пары процентов скорости).
  Проверка: `Cargo.toml` `[profile.release] overflow-checks = true`; `cargo build --release`.
