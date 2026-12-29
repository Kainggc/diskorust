# Настройки, хранение и портативность

Область: `yd-core::{settings, store}`, `yd-service::account`, `AppService::{settings, update_settings}`. ID: **S-1…**.

## Значения по умолчанию

- **S-1. `AppSettings` (JSON в `state.db`, таблица `settings`, ключ настроек).**

| Поле | По умолчанию | Назначение |
|---|---|---|
| `schema_version` | 1 | версия схемы настроек |
| `concurrency` | 16 | одновременных передач файлов (общий лимит по всем задачам), 1..=128 |
| `theme` | `light` | тема оформления (`light` — светлая, `mint` — «Светлая мята», `dark` — тёмная, `neon` — «Тёмная неон»); выбор в «Настройках» → «Оформление» сохраняется в `state.db` и применяется при следующем запуске |
| `verify_after_download` | true | проверять хэши при скачивании |
| `keep_part_on_cancel` | true | оставлять `.part` после отмены |
| `preserve_root_folder` | true | сохранять корневую папку ссылки |
| `overwrite_uploads` | false | перезаписывать при выгрузке |
| `default_dest_dir` | None → `Загрузки\yadirust` | папка скачивания по умолчанию |
| `total_format` | МБ | единицы общего счётчика |
| `files_format` | ГБ | единицы размеров файлов |
| `log_open` | false | журнал развёрнут |
| `oauth_client_id` | None | ClientID приложения для входа по коду |
| `oauth_client_secret` | None | Client secret (в `state.db` НЕ пишется, см. S-3) |
| `oauth_device_id` | None | id устройства для device flow |
| `account_auth_method` | None | `code` или `token` — как подключён аккаунт |
| `check_updates_on_start` | true | проверять обновления при запуске |
| `last_update_check` | None | мс Unix последней проверки (автопроверка не чаще раза в сутки) |
| `notify_sound_complete` | true | звук при успешном завершении задачи |
| `notify_sound_error` | true | звук при ошибке задачи |
| `notify_sound_file_complete` / `notify_sound_file_error` | None / None | свои WAV-файлы для завершения и ошибки (None — системный звук) |
| `show_ip` | false | показывать IP в полоске подключения (запоминается) |
| `speed_limit_kbps` | 0 | общий лимит скорости скачивания/выгрузки, Кбит/с (в GUI/CLI — Мбит/с; 0 — без ограничения) |
| `ui_window_width` / `ui_window_height` | None | запоминаемый размер окна, px |
| `ui_left_panel_width` | None | запоминаемая ширина левой панели задач, px (240–680) |
| `ui_log_height` | None | запоминаемая высота развёрнутого журнала, px (80–600) |

  Проверка: `settings::tests::byte_format_gb_and_mb`, `theme_preference_serde_and_labels`, `explicit_default_dir_wins_over_user_downloads`, `service::tests::settings_persist_and_default_dir_applies`, `mint_theme_persists`, `neon_theme_persists`, `notify_sound_settings_validate_and_persist`.
- **S-2. Изменение настроек.** `PATCH /api/v1/settings` → `AppService::update_settings`: валидирует и сохраняет в Store; при ошибке валидации ничего не меняется. Валидации: `concurrency` 1..=128; `default_dest_dir` не пустой; пустая строка в `oauth_client_id`/`oauth_client_secret` очищает поле. `concurrency` применяется движком сразу как общий лимит одновременных передач файлов для всех задач (активные передачи не прерываются; новые берут новый лимит). `overwrite_uploads` — значение по умолчанию для галочки «Перезаписывать существующие файлы» в окне выгрузки (разовая галочка в окне настройку не меняет). `theme` — тема оформления (`light`/`mint`/`dark`/`neon`), сохраняется в `state.db`; GUI пишет её при переключении темы и применяет при старте, CLI — `settings --theme light|mint|dark|neon`. `notify_sound_file` — абсолютный путь без `..` к существующему файлу `.wav`; пустой путь очищает поле (системный звук); ошибка в файле звука не меняет остальные настройки из патча. Остальные настройки читаются при создании задачи/в GUI.
  Проверка: `settings_persist_and_default_dir_applies` (в т.ч. `engine().concurrency() == 4`), `notify_sound_settings_validate_and_persist`, `settings_api_does_not_leak_oauth_secret`.

## Версии схемы и база

- **S-3. Версии схемы.** `SETTINGS_SCHEMA_VERSION = 1`; настройки от более новой версии программы (`schema_version > 1`) отклоняются при запуске (400/ошибка старта) — старая версия не перезапишет незнакомые поля. `DB_SCHEMA_VERSION = 1` хранится в `settings` под ключом `db_schema_version`; база от более новой версии не открывается (`InvalidInput`, текст «база state.db создана более новой версией…»).
  Проверка: `store::tests::schema_version_is_recorded_and_newer_db_is_refused`, `service::tests::newer_settings_schema_is_refused`.
- **S-4. Хранилище (redb, чистый Rust).** Таблицы: `tasks` (id → JSON `Task`), `files` (ключ `task_id:idx` → JSON `FileEntry`), `settings` (строка → строка), `public_links` (task_id → JSON `Vec<PublicLink>`), `scan_checkpoints` (task_id → JSON состояния обхода; удаляется при завершении обхода, удалении задачи и если список файлов уже сохранён). Списки/замены/удаления файлов идут по диапазону ключей задачи (`range(«task_id:»..«task_id;»)`) без полного скана; список файлов читается страницами (`files_page`/`files_count`). Задачи в списке — новые сверху.
  Проверка: `task_roundtrip`, `tasks_sorted_newest_first`, `files_of_other_tasks_are_not_touched`, `files_page_and_count`, `files_replace_and_list_ordered`, `delete_task_removes_files`, `settings_roundtrip`, `scan_checkpoint_roundtrip_and_delete_task_cleans`.

## Секреты

- **S-5. OAuth-токен и Client secret — в диспетчере учётных данных Windows** (`keyring`, служба `yadirust`): access-токен `yandex-disk-oauth-token`, метаданные токена (refresh-токен, `expires_at`, `refreshed_at` — JSON) `yandex-disk-oauth-meta`, секрет `yandex-oauth-client-secret`. В файлы и `state.db` не пишутся. `AppSettings.oauth_client_secret` помечен `skip_serializing`; при запуске старый секрет из `state.db` переносится в хранилище, стирается из настроек и база сжимается (`Store::compact`, `CompactionMode::Maximum`) — остатков секрета в файле нет. Ошибка хранилища при сохранении секрета → 400, остальные настройки не меняются; ошибка сохранения access-токена в `set_token` → 500 `token_save_failed` с откатом токена (аккаунт не считается подключённым). Секрет наружу не отдаётся: в ответах API/MCP поле всегда `null`, признак — `oauth_client_secret_set`.
  Проверка: `settings_api_does_not_leak_oauth_secret`, живая проверка (`cmdkey /list`, `grep oauth_client_secret state.db` = 0).
- **S-6. Права на файлы.** `control.json` пишется атомарно (temp-файл в той же папке + `MoveFileExW` с заменой; `file_acl::write_atomic_file`) и наследует обычные права папки данных — owner-only DACL не ставится, чтобы после переустановки Windows новый пользователь мог открыть базу и заменить устаревший `control.json` (N-26). `state.db` и `logs` также наследуют права папки; старые owner-only DACL от 0.9.x возвращаются к наследованию при запуске (`file_acl::restore_inherited_acl`).
  Проверка: `file_acl::tests::{write_atomic_file_inherits_folder_dacl, restore_inherited_acl_removes_private_dacl}`, `service::tests::old_private_state_db_acl_is_restored_to_inherited`.

## Портативность и расположение данных

- **S-7. Портативные данные.** По умолчанию всё рядом с `diskorust.exe`: `state.db`, `control.json`, `logs\`. Переопределение — переменная окружения `YADIRUST_DATA_DIR`. `%APPDATA%` не используется; старые данные из `%APPDATA%\YaDiskRust` при первом запуске переносятся.
  Проверка: `control_info_roundtrip`, живая проверка.
- **S-8. Токен/секрет общие на пользователя Windows.** Хранилище ключей не привязано к папке программы: копии Diskorust на одном ПК видят один аккаунт; задачи, настройки и публичные ссылки у каждой копии свои (в её `state.db`). Отключение аккаунта (`logout`) удаляет токен для всех копий.
  Проверка: вручную (следствие S-5).

- **S-9. OAuth device flow, refresh-токен и проверка URL.** `POST /device/code` → `verification_url` принимается только `https://oauth.yandex.ru/...` (без логина/порта/переводов строк; иначе — стандартный `https://oauth.yandex.ru/device`). Опрос `/token` (`grant_type=device_code`): `authorization_pending` — ждать, `slow_down` (RFC 8628) — увеличить интервал на 5 с (до 120 с), ошибки — в состояние ошибки. В ответе токена читаются `refresh_token` и `expires_in`; `set_token_oauth` сохраняет их в `yandex-disk-oauth-meta`. Фоновый цикл (после старта контрольного API) проверяет необходимость обновления каждые 6 ч: обновляет `grant_type=refresh_token` заранее (за 7 дней до `expires_at`) или через 80 дней после получения/обновления; новые `access_token`/`refresh_token` сохраняются в хранилище и подставляются всем клонам `DiskClient`. При 401/403 в `account_info` — одна попытка refresh и повтор. Ручной ввод токена очищает метаданные refresh. PKCE (`code_challenge`/`code_verifier`) Яндекс поддерживает в authorization code flow (`authorize`), в используемом device_code flow параметров PKCE в документации нет; `client_secret` в device flow необязателен и передаётся только если задан.
  Проверка: `oauth::tests::{device_flow_request_and_poll, refresh_token_exchange_and_parsing, poll_token_returns_slow_down, verify_url_accepts_only_yandex_https}`, `service::tests::token_refresh_schedule_is_before_expiry_and_every_80_days`, `token_check_network_error_is_not_bad_token`, `account_error_is_auth_only_for_401_403`.

- **S-11. Настройки MCP.** `AppSettings.mcp_enabled` (по умолчанию `false` — MCP выключен), `mcp_allow_write` (по умолчанию `false` — только чтение), `mcp_allowed_paths: Vec<PathBuf>` (по умолчанию пусто). В «Настройках» → вкладка «MCP»: чекбокс «Включить MCP-сервер», чекбокс «Разрешить изменение (режим --allow-write)», список разрешённых папок с «Добавить»/«Обзор…»/«Убрать». `update_settings` проверяет пути: непустые, абсолютные, без `..`, дубликаты без учёта регистра убираются; ошибка → 400, настройки не меняются. `mcp`-сервер читает эти поля через `GET /api/v1/settings` на каждый `tools/list`/вызов, поэтому переключатели действуют сразу. CLI: `settings --mcp-enabled on|off`, `--mcp-allow-write on|off`, `--mcp-allow-path <DIR>` (можно несколько), `--clear-mcp-paths`; без флагов печатает состояние MCP.
  Проверка: `mcp_settings_default_off_and_paths_validate`, `mcp_policy_hides_write_tools_and_can_disable_everything`, живая проверка.
- **S-12. Звук уведомлений (GUI).** `notify_sound_complete` и `notify_sound_error` (оба по умолчанию `true` — отдельные галки для завершения и ошибки; старый CLI-флаг `--notify-sound` меняет оба); у каждого события свой WAV: `notify_sound_file_complete` и `notify_sound_file_error` (`None` — системный звук; пустой путь в PATCH — сбросить на системный; проверка абсолютного пути, `.wav`, без `..`, файл существует). В GUI две строки «Звук для завершения» / «Звук для ошибки» с кнопками «Выбрать WAV…», «Проверить», «Системный»; CLI — `--notify-sound-file-complete/--notify-sound-file-error`. `yd-app::sound`: свой файл играется через `PlaySoundW` (`SND_FILENAME|SND_ASYNC|SND_NODEFAULT`), при отсутствии/ошибке — системный `MessageBeep` (успех `MB_ICONASTERISK`, ошибка `MB_ICONHAND`). GUI в `refresh` сравнивает статусы задач с прошлым снимком: при переходе задачи в `Completed` или `Failed` (кроме первого снимка при запуске — старые завершённые задачи звуком не сопровождаются) играет один звук на пачку событий; `Canceled`/`Paused`/`Removed` звуком не сопровождаются. В «Настройках» → «Уведомления»: галка, путь/«Системный звук», «Выбрать WAV…» (диалог с фильтром `.wav`), «Проверить» (проиграть текущий), «Системный» (очистить свой файл при наличии). Переключатели сохраняются сразу (`notify_sound`, `notify_sound_file`). CLI: `settings --notify-sound on|off`, `--notify-sound-file <WAV>`, `--clear-notify-sound-file`; без флагов печатает состояние.
  Проверка: `notify_sound_settings_validate_and_persist`, вручную (кнопка «Проверить», завершение/ошибка задачи).
- **S-10. Приватность проверки подключения.** Внешний гео-сервис `ipwho.is` (страна/город/провайдер по публичному IP) вызывается только при `netcheck_external_geo = true` (по умолчанию `false`); без согласия запрос идёт только к эндпоинту Яндекса за IP, `ConnectionInfo.geo_skipped = true`, подпись — «гео отключено». В «Настройках» → «Приватность» — чекбокс с честным пояснением, что включение отправляет публичный IP стороннему сервису; CLI `settings --netcheck-geo on|off` и строка в выводе `settings`. API/CLI/MCP используют настройку сервиса.
- **S-13. Режим конфиденциальности для скриншотов.** `AppSettings.privacy_mode` (`#[serde(default)]`, по умолчанию `false`; `SettingsPatch.privacy_mode`; CLI `settings --privacy-mode on|off`; GUI «Настройки» → «Оформление» → «Для скриншотов»). Это только отображение: данные, настройки и действия не меняются. При включённом режиме в GUI подменяются: названия задач — «Задача N»; ссылки — `<ссылка>`; пути — `<путь>`; имена файлов и папок — «Файл N» / «Папка N»; IP и гео в полоске подключения — «Подключение к ЯД: скрыто»; логин аккаунта в «Настройках» — «Аккаунт скрыт»; строка подключения MCP — `<папка с Diskorust>\diskorust-mcp.exe`, разрешённые папки MCP — `<путь>`; записи журнала — «Событие журнала (подробности скрыты)» / «Ошибка (подробности скрыты)»; тексты ошибок в детали и аккаунте — нейтральные. Кнопка и поле переименования задачи скрыты, чтобы не показать старое название.
  Проверка: `netcheck::tests::summary_short_without_ip`, `netcheck::external_geo_is_only_called_with_consent` (без согласия geo-запросов 0, с согласием — 1).
- **S-14. Общий лимит скорости.** `speed_limit_kbps` — в **Кбит/с** (по умолчанию `0` — без ограничения; допустимо 0…10 000 000 Кбит/с, т.е. 0…10 000 Мбит/с; GUI «Настройки» → «Основные» → «Ограничение скорости, Мбит/с» принимает дробные, например `2.5`; CLI `settings --speed-limit-mbps 2.5`; подпись `yd_core::settings::speed_limit_label`). Общий token-bucket (`yd-engine::limits::SpeedLimiter`, байт/с = Кбит/с × 1000 / 8) для скачивания и выгрузки, действует на лету (`Engine::set_speed_limit_kbps`); отмена/пауза сразу прерывает ожидание. Проверка: `limits::tests::speed_limiter_throttles_and_cancels`, `service::tests::speed_limit_show_ip_and_layout_persist`.
- **S-15. Запоминание окна и панелей.** `ui_window_width`/`ui_window_height` (окно открывается в сохранённом размере, размер сохраняется через ~0,6 с после окончания изменения), `ui_left_panel_width` (сохраняется после перетаскивания разделителя, 240–680 px), `ui_log_height` (журнал тянется за полосу-разделитель, 80–600 px). Настроек в GUI нет — только автоматическое запоминание. Проверка: `service::tests::speed_limit_show_ip_and_layout_persist`.
- **S-16. Показ IP.** `show_ip` (по умолчанию `false`) переключается правой кнопкой по полоске подключения и сохраняется между запусками (`toggle_show_ip`). В режиме конфиденциальности полоска всё равно показывает «скрыто». Проверка: `speed_limit_show_ip_and_layout_persist`.
