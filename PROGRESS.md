# PROGRESS.md — журнал (новые записи сверху)

## 29.12.2026 — история переписана: один коммит — одна фича (сессия 8, доп. 108)
- После v0.9.7 смешанные коммиты разбиты по фичам (хэши в записях ниже — до переписывания истории): `144dfc8` → 5 коммитов (безопасный control.json, `login --token-stdin`, ошибки аккаунта, окно файлов 100, MCP/версия 0.9.8); `2393e9e` → 3 (slow_down/URL, refresh-токен, ошибки токена); `5c6a6d8` → 3 (кэш папок, место/ошибки, Retry-After). Теги `v0.9.8` (4294530) и `v0.9.9` (fea16c9) переставлены на пересобранные коммиты версий; дерево файлов совпадает с прежним HEAD (кроме этой записи). Ветка-бэкап до чистки: `backup/pre-feature-split`. Все тесты/clippy/fmt зелёные.

## 29.12.2026 — release: overflow-checks = true (сессия 8, доп. 107)
- `Cargo.toml` `[profile.release]`: добавлено `overflow-checks = true` (арифметика смещений/размеров в release проверяется, нет тихого переполнения). Спека `nfr.md` N-28. Проверено: `cargo check --release --workspace` (после правки; release-сборка архивов не пересобиралась — версия не поднималась).

## 29.12.2026 — доступность: gpui-kit 1.2 и имена иконок пауза/продолжить (сессия 8, доп. 106)
- `crates/yd-app/Cargo.toml`: `gpui-kit 1.1` → **1.2** (`gpui-kit 1.2.0`, `gpui-component 1.2.0`, `gpui-base 1.2.0`, `Cargo.lock`); `cargo check -p yd-app` без ошибок и без правок API (доступность Input/Editor и клавиатура компонентов из 1.2).
- `ui_master.rs`: круглая кнопка пауза/продолжить получила `.role(Role::Button)` и `.aria_label("Пауза"/"Продолжить")` (доступное имя для screen reader). Спека `ui.md` UI-7 (Приватность), новая UI-12. Проверено: `cargo check -p yd-app` чисто.

## 29.12.2026 — прокси: системные настройки Windows (сессия 8, доп. 105)
- `Cargo.toml`: в workspace-зависимости `reqwest` добавлена feature `system-proxy` (`hyper-util/client-proxy-system`) при сохранении `default-features = false` → системный прокси Windows и `HTTP(S)_PROXY`/`NO_PROXY` подхватываются автоматически для всех клиентов (`yd-api` DiskClient/MailRu/проверка подключения/обновления). Проверено `cargo tree -p yd-api -e features` (reqwest `system-proxy` → hyper-util `client-proxy-system`), `cargo check -p yd-api`. Спека `nfr.md` N-27.

## 29.12.2026 — защита папки данных от других пользователей (сессия 8, доп. 104)
- `file_acl.rs`: `restrict_dir_to_owner(path)` — на Windows DACL `D:P(A;OICI;FA;;;OW)(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)` (наследуемая), на Unix `0700`; `imp::restrict_with_sddl` + `DIR_SDDL`. `AppService::with_options` применяет к `paths.data_dir` и `paths.logs_dir()` до открытия `state.db`, существующие файлы журналов — `restrict_to_owner`; `state.db` уже ограничивается отдельно. Тест `restrict_dir_creates_owner_only_inheritable_dacl` (папка OW/OICI, без WD/AU/BU; созданный внутри файл наследует OW без AU). Спека `nfr.md` N-6/N-26. Примечание: сам `state.db` не шифруется (портативность между ПК) — защита на уровне прав ОС. Проверено: `cargo test -p yd-service --lib file_acl` (4 ok).

## 29.12.2026 — приватность: гео проверки подключения только с согласия (сессия 8, доп. 103)
- `netcheck.rs`: `ConnectionInfo.geo_skipped`; `connection_info()` больше не вызывает `ipwho.is` (по умолчанию только IP с эндпоинта Яндекса), `connection_info_with_external_geo(allow)` вызывает гео только при `allow=true`; `connection_info_sources(...)` для тестов; `short_ru()` при отключённом гео — «гео отключено». `AppSettings.netcheck_external_geo` (по умолчанию `false`) + `SettingsPatch` + `update_settings`; `AppService::connection_info` передаёт настройку. GUI: «Настройки» → «Приватность» — чекбокс «Гео проверки подключения через сторонний сервис ipwho.is» + пояснение, что включение отправляет публичный IP стороннему сервису; после переключения подключение перепроверяется. CLI: `settings --netcheck-geo on|off`, строка в выводе `settings`, в `connection` — «Гео: отключено…» при выключенном. Тест `netcheck::external_geo_is_only_called_with_consent` (0 geo-запросов без согласия, 1 с согласием) + unit `summary_short_without_ip`. Спеки: `settings.md` S-10, `ui.md` UI-6. Проверено: `cargo test -p yd-api --test netcheck` (3 ok), `cargo check -p yd-app -p yd-cli` чисто.

## 29.12.2026 — аудит, п.13 (3/3): чужой файл того же размера не считается готовым без хэша (сессия 8, доп. 102)
- `download.rs` `download_one`: ранний возврат `Done` для существующего итогового файла теперь только при включённой проверке хэша и совпадении (раньше при `verify_after_download=false` хватало совпадения размера — чужой файл с тем же размером считался скачанным). Без проверки хэша файл перекачивается в `.part` и заменяет итоговый. Тест `existing_same_size_file_is_not_trusted_without_hash_check` (20 КБ, чужой файл того же размера → итог совпадает с источником, файл реально скачан). Спеки `download.md` D-9/D-14. Проверено: `cargo test -p yd-engine --test download` (22 ok).

## 29.12.2026 — аудит, п.13 (2/3): sync_all перед переименованием .part (сессия 8, доп. 101)
- `download.rs`: `sync_file_before_rename(part)` — перед `rename` открывает `.part` на запись и вызывает `sync_all` (Windows `FlushFileBuffers`, Unix `fsync`); ошибка → файл `Failed` с «не удалось сбросить .part на диск», итоговое имя не появляется. Тест `sync_before_rename_flushes_and_renames` (unit, async). Спека `download.md` D-8. Проверено: `cargo test -p yd-engine` (21 download ok).

## 29.12.2026 — аудит, п.13 (1/3): проверка Content-Range при 206 (сессия 8, доп. 100)
- `download.rs`: `parse_content_range` + `check_partial_content` — у 206 обязателен `Content-Range: bytes start-end/total`, `start == offset` (смещение `.part`), `total == slot.size` при известном размере (и число обязательно, `*` отвергается); некорректный/чужой диапазон отбрасывается без записи в `.part`, файл-прогресс и `.part` сбрасываются, попытка повторяется с нуля (до `retries`). Тесты: `content_range_parser_rejects_bad_headers`, `wrong_content_range_is_rejected_and_retried_from_zero` (начало 0 вместо 150000 → повтор с нуля, файл целый), `wrong_content_range_total_is_rejected` (start верный, total 999999 вместо 3000 → отказ и повтор). Спека `download.md` D-8. Проверено: `cargo test -p yd-engine --test download content_range` (2 ok).

## 29.12.2026 — версия 0.9.9 (сессия 8, доп. 99)
- Версия воркспейса 0.9.8 → **0.9.9** по просьбе автора (после аудит-пунктов 10 и 12); `Cargo.lock` — `yd-* 0.9.9`. Коммиты: п.10 — `2393e9e`, п.12 — `5c6a6d8`.
- `CHANGELOG.md`: в конец добавлен раздел «0.9.9 — Надёжный OAuth и бережная выгрузка». `TASKS.md`/`REQUIREMENTS.md` — имя архива 0.9.9.
- Release-сборка: `yadirust-cli --version` и `yadirust-mcp --version` → `0.9.9`.
- Архив `dist/yadirust-0.9.9-win64.zip` (20 277 111 байт, 7 файлов, `testzip` ок), SHA-256 `44f5d67754485e254a8ffbd258f838b255404b8cfd5c7acb606751c5446da2bc` (`dist/SHA256SUMS.txt`); старых архивов в dist нет.
- Git: коммит «Версия 0.9.9: надёжный OAuth и бережная выгрузка» + тег `v0.9.9`.

## 29.12.2026 — аудит, п.12: выгрузка — кэш и параллельное создание папок, место на Диске, понятные ошибки, Retry-After (сессия 8, доп. 98)
- Папки (`upload.rs`, `engine.rs`): `FolderCache` в `TaskRuntime` (`tokio::sync::Mutex<HashMap<String, Arc<tokio::sync::Mutex<bool>>>>`), `ensure_folder_cached(engine, rt, dir)` — одна папка создаётся один раз (per-folder lock; воркеры в той же папке ждут), разные папки создаются параллельно; ошибки/остановка не кэшируются (`forget`), 409 «уже существует» — ок; ретраи с `failure_delay` (Retry-After ≤300 с). В `upload_coordinator` предсоздание папок: сортировка по глубине (`matches('/').count()`), уровни по очереди, внутри уровня `futures::stream::iter(...).buffer_unordered(folder_conc)` (4..16); неудачи логируются. `upload_one` больше не вызывает `create_folder` на каждый файл/попытку — только `ensure_folder_cached` через `tokio::select!` с отменой. Тест `folders_are_created_once_and_in_parallel` (8 подпапок: `folder_calls == 9`, `max_parallel_folders >= 2` при задержке 60 мс).
- Свободное место: перед стартом выгрузки (после обхода) `GET /v1/disk`; `insufficient_space_message(required,total,used)` — если суммарный объём файлов > `total-used`, задача сразу `Failed` с «недостаточно места на Яндекс.Диске: для выгрузки нужно …, свободно … (занято … из …)»; 401/403 → Failed с пояснением про токен; прочие ошибки `disk_info` — warning и продолжение. Тест `upload_fails_early_when_disk_has_not_enough_space` (href/folder не вызываются, файлы не отправлены); unit `space_check_warns_before_upload`.
- Ошибки Яндекса по-русски (`explain_upload_error`): 413 — размер больше допустимого для тарифа; 423 `UPLOAD_TRAFFIC_LIMIT_EXCEEDED` — исчерпан месячный лимит загрузки (иначе — загрузка заблокирована, 423); 507 — недостаточно места; 401/403 — токен/доступ; применено в ссылке, чанке, проверке, папке. Тесты `upload_error_messages_are_russian`, `upload_423_traffic_limit_is_explained_in_russian`.
- `Retry-After`: в `upload.rs` перезапуск после устаревшей ссылки теперь `failure_delay(&e, cfg, link_restarts)` (учитывает заголовок, ≤300 с) вместо `backoff`; в `download.rs` `retry_after()` ограничен сверху `MAX_RETRY_AFTER_SECS` через `capped_retry_after` (и в обходе, и в потоке/файле); тест `retry_after_is_capped_for_huge_server_values` (15 → 15, 86400/u64::MAX → 300). Тестовый мок `tests/upload.rs`: `folder_calls`/`folder_delay_ms`/`folder_inflight`/`max_parallel_folders`, `disk_space`, `href_fail`, маршрут `GET /v1/disk`.
- Спеки: `upload.md` U-3 (кэш/параллельность), U-5 (Retry-After при перезапуске), новая U-12 (место/ошибки/Retry-After); `download.md` D-10 (лимит 300 с везде) + тест. Проверено: `cargo test --workspace` зелёный (yd-engine 13+19+5+14, yd-api 30, yd-service 11+6), clippy/fmt чисто; `cargo deny` не перезапускался (зависимости не менялись). Версия остаётся 0.9.8.

## 29.12.2026 — аудит, п.10: OAuth — refresh-токен, slow_down, проверка verification_url, ошибки сохранения/сети (сессия 8, доп. 97)
- `yd-api/src/oauth.rs`: `OAuthToken` читает `refresh_token: Option<String>` и `scope`; `OAuthClient::refresh_token(app, refresh_token)` — POST `/token` с `grant_type=refresh_token`, `refresh_token`, `client_id` и (если задан) `client_secret`. `TokenPoll::SlowDown` для RFC 8628 `slow_down` (разбор кода ошибки из JSON, а не подстроки). `DeviceCode::verify_url()` принимает только `https://oauth.yandex.ru/...` (схема https, точный хост, без порта/логина/пароля/переводов строк, путь с `/`), иначе стандартный `https://oauth.yandex.ru/device` — чужой URL из ответа не открывается. Тесты: `refresh_token_exchange_and_parsing`, `poll_token_returns_slow_down`, `verify_url_accepts_only_yandex_https`.
- Обновление токена: `account.rs` — `TokenMeta { refresh_token, expires_at, refreshed_at }` в keyring (`yadirust` / `yandex-disk-oauth-meta`, JSON), `load_token_meta/save_token_meta/delete_token_meta`; `service.rs` — `token_meta: RwLock<TokenMeta>`, `refresh_lock`, загрузка при старте, `set_token_oauth` сохраняет refresh/expires из ответа device flow, ручной токен очищает метаданные, `logout` удаляет. `token_needs_refresh`: за 7 дней до `expires_at` или через 80 дней после получения/обновления (рекомендация Яндекса — раз в 3 месяца); фоновый цикл в `start_control` (каждые 6 ч; только при `persist_token`) вызывает `refresh_access_token()` (сохраняет новые access/refresh в keyring и подставляет в `DiskClient` — клоны видят через Arc<RwLock>); `account_info` при 401/403 один раз обновляет токен и повторяет запрос. Тест `token_refresh_schedule_is_before_expiry_and_every_80_days`.
- Опрос device flow: `interval` изменяемый, `SlowDown` → +5 с (до 120 с), `set_token_oauth`; сообщение ошибки «токен получен, но подключить аккаунт не удалось».
- `set_token_with_method` → `set_token_inner`: ошибка `save_token` больше не только warn — откат токена и `ApiError::Api { status: 500, code: "TokenSaveFailed" }`; сетевые/429/5xx ошибки проверки больше не превращаются в 400 BadToken (возвращается исходная ошибка; BadToken только 400/401/403 от Яндекса). `h_set_token`: `map_set_token_error` — 400 `bad_token` (EmptyToken/BadToken), 500 `token_save_failed`, 502 `yandex_api` (сеть/429/5xx). Тест `token_check_network_error_is_not_bad_token`.
- PKCE проверен по документации Яндекса: `code_challenge`/`code_verifier` есть в authorization code flow (`authorize`), но в используемом screen-code-oauth (`POST /device/code`, `grant_type=device_code`) параметров PKCE нет; `client_secret` в device flow необязателен и отправляется только если задан (`oauth_app`).
- Спеки: `settings.md` S-5 (meta в keyring, `token_save_failed`), новая S-9 (device flow/refresh/URL/PKCE), `local-api.md` A-3/A-4 (`token_save_failed`, `yandex_api`, device), `nfr.md` N-6/N-8. Проверено: `cargo test --workspace` зелёный (yd-api 30, yd-service 11+6), clippy/fmt чисто. Версия пока 0.9.8 (по просьбе не поднималась).

## 29.12.2026 — версия 0.9.8 (сессия 8, доп. 96)
- Версия воркспейса 0.9.7 → **0.9.8** по просьбе автора (после п.9 и п.11 аудита); `Cargo.lock` — `yd-* 0.9.8`. Коммиты: п.9 — `b0ca0d8`, п.11 — `144dfc8`.
- `CHANGELOG.md`: в конец добавлен раздел «0.9.8 — Безопасный MCP и локальный API». `TASKS.md`/`REQUIREMENTS.md` — имя архива 0.9.8.
- Release-сборка: `yadirust-cli --version` и `yadirust-mcp --version` → `0.9.8`; `cargo deny check` — `advisories ok, bans ok, licenses ok, sources ok`.
- Архив `dist/yadirust-0.9.8-win64.zip` (20 182 351 байт, 7 файлов, `testzip` ок), SHA-256 `7a65f489d16d20f3a28a637b31abb34a48112e55868373ff43d32d553dbbeb88` (`dist/SHA256SUMS.txt`); старый `yadirust-0.9.7-win64.zip` удалён.
- Git: коммит «Версия 0.9.8: безопасный MCP и локальный API» + тег `v0.9.8`. Закрыты пункты 9 и 11.

## 29.12.2026 — аудит, п.11: локальный API и CLI — аккаунт, control.json, stdin-токен, окно файлов (сессия 8, доп. 95)
- `h_account`/`AccountResponse` (`dto.rs`, `server.rs`): добавлены `auth_error: bool` и `error: Option<String>`. `account_response()`: Ok → connected=true, token_present=true, account=Some, auth_error=false, error=None; 401/403 при сохранённом токене → connected=false, token_present=true, account=None, auth_error=true, error=Some; прочие ошибки (сеть, 429, 5xx) → connected=token_present (true), token_present=true, account=None, auth_error=false, error=Some; без токена (401 NoToken) → connected=false, token_present=false, auth_error=false, error=None. Пустой токен не отдаётся. Тест `account_error_is_auth_only_for_401_403` (401/403/429/500/502/503 + Ok). CLI `account` различает «Токен отклонён Яндексом», «Не удалось проверить аккаунт: … Токен сохранён» и «не подключён»; MCP `yd_get_account` отдаёт новые поля (описание обновлено).
- `control.json`: `file_acl::write_private_file` — на Windows temp-файл в той же папке создаётся `CreateFileW` с `SECURITY_ATTRIBUTES`, где `lpSecurityDescriptor` из SDDL `D:P(A;;FA;;;OW)(A;;FA;;;SY)(A;;FA;;;BA)` (DACL применяется в момент создания, без окна доступности), запись `WriteFile` + `FlushFileBuffers`, закрытие, `MoveFileExW(MOVEFILE_REPLACE_EXISTING|MOVEFILE_WRITE_THROUGH)`; при ошибке temp удаляется. На Unix — `OpenOptions::create_new().mode(0o600)` + `sync_all` + `rename`. `control.rs::write_control_info` использует `write_private_file` (постфактумный `restrict_to_owner` больше не нужен; для `state.db` остался). Комментарий токена исправлен: 256 бит (два UUID v4, 64 hex). Тесты: `write_private_file_is_atomic_and_leaves_no_temp`, `write_private_file_has_owner_only_dacl` (GetNamedSecurityInfoW + ConvertSecurityDescriptorToString: есть OW/SY/BA, нет WD/AU/BU), `control_info_roundtrip` (len==64 hex). В `yd-service/Cargo.toml` добавлены `sha2`, `subtle`, windows-sys feature `Win32_Storage_FileSystem`; в workspace `subtle = "2"`.
- Сравнение токена: `server::token_matches` — SHA-256 обоих значений + `subtle::ConstantTimeEq` (без раннего выхода по длине/байтам).
- CLI `login`: позиционный `<токен>` удалён; `yadirust-cli login --token-stdin` читает токен из stdin (обрезает пробелы/CRLF, пустой — ошибка и выход 1) и вызывает `set_token`; без флага — прежний вход по коду. Проверено: `login secret-token` → clap «unexpected argument», exit 2; `login --help` показывает только `--token-stdin`.
- Окно файлов по умолчанию: `DEFAULT_TASK_FILES_LIMIT = 100` (`yd_service::dto`); `h_get_task` без `limit` отдаёт 100 (явный `limit=0` — весь список); `ControlClient::get_task_page` всегда передаёт `offset`/`limit` (чтобы `get_task()` с `limit=0` остался полным для совместимости, а CLI/MCP управляли окном явно); CLI `task` всегда окно, `--limit` по умолчанию 100 (`--limit 0` — все). Спеки: `local-api.md` A-1 (256 бит + subtle), A-2 (DACL сразу + atomic), A-4 (account поля + limit=100 по умолчанию), A-5 (окно по умолчанию 100); `settings.md` S-6; README — `login --token-stdin`. Комментарии `--control-file` в CLI/MCP исправлены на портативный `control.json` рядом с yadirust.exe.
- Проверено: `cargo test --workspace` — все зелёные (yd-service lib 9, control_api 6, yd-mcp 3, остальные как прежде); `cargo clippy --workspace --all-targets -- -D warnings` чисто; `cargo fmt --all -- --check` ок.

## 29.12.2026 — аудит, п.9: MCP — ревизия 2026-07-28, аннотации, пагинация, недоверенные данные (сессия 8, доп. 94)
- `rmcp` 3.17.0 → **3.17.1** (rmcp-macros тоже 3.17.1; `crates/yd-mcp/Cargo.toml` `version = "3.17.1"`; `Cargo.lock`). В rmcp 3.17.1 актуальная ревизия MCP `2026-07-28` поддерживается (ProtocolVersion::LATEST = V_2026_07_28, NO_INITIALIZE; stateless-запросы с `_meta` protocolVersion/clientCapabilities/clientInfo, `resultType`, discover lifecycle); проба по stdio: stateless `tools/list` с `_meta` версии `2026-07-28` без initialize вернул 17 инструментов, `resultType: "complete"`; старый lifecycle тоже работает.
- Аннотации у всех 17 инструментов: `#[tool(title=..., annotations(title=..., read_only_hint=..., destructive_hint=..., idempotent_hint=..., open_world_hint=...))]`. Read-only: yd_get_status/list_tasks/get_task/get_account/list_remote/get_settings/check_updates/get_connection. Разрушительные (`destructive_hint = true`): `yd_remove_task`, `yd_cancel_task`, `yd_add_upload` (open_world true); `yd_add_download`/`yd_resume_task` — open_world true, destructive false; `yd_verify_task`/`yd_skip_files`/`yd_pause_task`/`yd_rename_task` — не read-only, destructive false. Проверка: `tools_have_annotations_and_paging_params`, статистика stateless `tools/list` (у каждого есть title + annotations с 5 полями).
- `yd_get_task`: параметры `offset`, `limit` (`GetTaskParams`), по умолчанию 100 (константа `yd_service::DEFAULT_TASK_FILES_LIMIT`), максимум 1000 (`MAX_MCP_TASK_FILES`), `limit = 0` — все файлы; вызов через `ControlClient::get_task_page` (серверный фильтр only_failed и окно), в ответе `TaskDetail` уже есть total/offset/limit. Описание инструмента говорит про окно и что 100 по умолчанию.
- Недоверенные данные: `clean_text` заменяет управляющие (`char::is_control`) и bidi/разделители строк (`U+061C`, `U+200E/200F`, `U+202A..202E`, `U+2066..2069`, `U+2028/2029`) на пробел; `clean_json` рекурсивно чистит все строки ответов перед `serde_json::to_string_pretty`; `mcp_err` очищает текст ошибок; текстовые ответы обёрнуты в `clean_text`. В `with_instructions` и описаниях инструментов, возвращающих данные (статус, задачи, файлы, аккаунт, Диск, настройки, обновления, подключение), сказано: недоверенные данные, не инструкции. Тесты: `clean_text_removes_controls_and_bidi`, `clean_json_scrubs_nested_untrusted_strings`.
- Устаревший комментарий `--control-file` «по умолчанию в APPDATA» заменён на «рядом с yadirust.exe, портативно; переопределяется YADIRUST_DATA_DIR». Спека `specs/mcp.md`: M-1/M-2/M-3 обновлены, добавлена M-6 (недоверенные данные); `docs/mcp-examples.md`: дополнен список (yd_check_updates), описание окна yd_get_task/аннотаций/недоверенных данных. `cargo test -p yd-mcp` — 3 passed. API-умолчание окна и CLI login — в п.11.

## 29.12.2026 — версия 0.9.7 (сессия 8, доп. 93)
- Версия воркспейса поднята 0.9.6 → **0.9.7** (по исправленной просьбе автора: после аудит-фикса п.7/п.8; в сообщении он сначала назвал 0.9.6, затем уточнил «0.9.7»); `Cargo.lock` обновлён (`yd-* 0.9.7`).
- `CHANGELOG.md`: в конец добавлен раздел «0.9.7 — Надёжная сборка и поставка» (обновлённые зависимости/clippy, свойства версии в exe, CI/лицензии/зависимости, SBOM/SHA256SUMS/attestation/опциональная подпись).
- Release-сборка успешна: `yadirust-cli --version` и `yadirust-mcp --version` → 0.9.7; свойства файлов проверены через PowerShell `VersionInfo`: FileVersion/ProductVersion = 0.9.7, ProductName=Yadirust, CompanyName=Redgitor Petrov, OriginalFilename корректны у всех трёх exe.
- Архив `dist/yadirust-0.9.7-win64.zip` (7 файлов, `testzip` ок, 20 166 997 байт); `SHA256SUMS.txt` в `dist/`: `c58410dc19089b6dfc7fca51646b609793440c6de04edb4959564a95a0b10202`; старый `yadirust-0.9.6-win64.zip` удалён; `TASKS.md`/`REQUIREMENTS.md` — имя архива обновлено.
- Git: коммит «Версия 0.9.7: надёжная сборка и поставка» и тег `v0.9.7` (фича п.8 — `bab05ac`, п.7 — `d84455a`).

## 29.12.2026 — аудит, п.8: CI и поставка (fmt, toolchain, SBOM, SHA256SUMS, attestation, свойства exe) (сессия 8, доп. 92)
- `rust-toolchain.toml`: канал `1.100.0`, компоненты clippy/rustfmt, profile minimal; `cargo fmt --all` прогнан по репозиторию (много файлов переформатировано), `cargo fmt --all -- --check` — чисто.
- `.github/workflows/ci.yml`: `cargo fmt --all -- --check`; toolchain в action `1.100.0` + components `clippy, rustfmt`; `taiki-e/install-action` теперь ставит только `cargo-deny`; шаг `cargo audit` убран — ворота по зависимостям через `cargo deny check` (`.cargo/audit.toml` остаётся опциональным локальным конфигом). SHA-пины и `permissions: contents: read` сохранены.
- `.github/workflows/release.yml`: триггеры `push tags v*` / `workflow_dispatch {tag}`; permissions `contents: write`, `id-token: write`, `attestations: write`; SHA-пины checkout v4.4.0, dtolnay/rust-toolchain, rust-cache v2.9.3, taiki-e/install-action v2.91.9 (`cargo-deny,cargo-cyclonedx`), `actions/attest-build-provenance` `4d101475…` (v4.2.2), `actions/upload-artifact` `cf430e03…` (v7.0.2). Шаги: Quality gates (fmt/clippy/test/deny), Build release, SBOM (cargo cyclonedx JSON для yd-app/yd-cli/yd-mcp → `sbom-app.cdx.json`/`sbom-cli.cdx.json`/`sbom-mcp.cdx.json`), Sign binaries (опционально: `YADIRUST_SIGN_PFX_BASE64` → временный pfx → `scripts/sign-release.ps1`, иначе пропуск с сообщением), Package and checksums (zip с бинарями/README/CHANGELOG/LICENSE/docs/SBOM; `SHA256SUMS.txt` для zip и SBOM; outputs tag/zip/zip_sha256), attestation (`subject-path`: zip + SHA256SUMS.txt), upload-artifact, Create GitHub Release (gh CLI, на тег, `gh release create` при отсутствии + `gh release upload --clobber`).
- `winresource` свойства exe: `crates/yd-app/build.rs` — FileDescription «Yadirust — загрузка и выгрузка Яндекс.Диска», ProductName, CompanyName «Redgitor Petrov», LegalCopyright «GPL-3.0-only, Redgitor Petrov», OriginalFilename/InternalName, FileVersion/ProductVersion из `CARGO_PKG_VERSION`, FILEVERSION/PRODUCTVERSION u64; `crates/yd-cli/build.rs` и `crates/yd-mcp/build.rs` — аналогично (без иконки), в их Cargo.toml добавлен `[build-dependencies] winresource = "0.1"`. Иконка у app сохранена; комментарий про отсутствие longPathAware-манифеста оставлен.
- `DEVELOPMENT.md`: разделы «Проверка зависимостей и CI» (toolchain, fmt, deny как ворота), «Релиз и поставка» (этапы release.yml, SBOM, SHA256SUMS, attestation, версия в свойствах) и «Подпись exe» (Azure Trusted Signing/SignPath для OSS + PFX-секрет в workflow + локальный PFX/thumbprint, `-CheckOnly`).
- Проверка: `cargo fmt --all -- --check` — ok; `cargo clippy --workspace --all-targets -- -D warnings` — чисто; `cargo test --workspace` — все зелёные; `scripts/sign-release.ps1 -CheckOnly` — signtool найден, сертификат не задан (подпись не выполнялась, сертификата по-прежнему нет). Спека: N-24 обновлена, N-25 добавлена. Версия поднимается до 0.9.7 отдельным коммитом.

## 29.12.2026 — аудит, п.7: зависимости, CI (audit/deny, pinned actions), подпись exe (сессия 8, доп. 91)
- Зависимости: `chrono = 0.4` убран из `yd-app` (оставался только для локального времени) — заменён на `time 0.3` (`local-offset`; `local_now/local_offset/date_of/format_local_hms` в `yd-app::startup`, `main.rs` журнал берёт `startup::format_local_hms()`); `zbus 5.19.0 → 5.19.1` (RUSTSEC-2026-0724; `cargo update -p zbus@5.19.0 --precise 5.19.1`, заодно `zbus_macros`). Прямой chrono остался только транзитивно у `rmcp`/`schemars` в `yadirust-mcp`. `time` уже был в lock через tracing-appender.
- `deny.toml`: `[graph] targets=["x86_64-pc-windows-msvc"]`; `[advisories] version=2, unmaintained="workspace"`; `[licenses] version=2` с белым списком (MIT, MIT-0, Apache-2.0, Apache-2.0 WITH LLVM-exception, BSD-2/3, ISC, Zlib, 0BSD, BSL-1.0, CC0-1.0, Unlicense, MPL-2.0, Unicode-3.0, GPL-3.0-only), confidence 0.8; `[bans] multiple-versions="warn"`; `[sources] unknown-registry/git="deny"`, allow crates.io. Локально `cargo-deny 0.22.3` (prebuilt в scratch): `advisories ok, bans ok, licenses ok, sources ok` (warnings только о дублях версий).
- `.cargo/audit.toml`: ignore информационных unmaintained-советников `RUSTSEC-2024-0436` (paste), `RUSTSEC-2026-0192` (ttf-parser), `RUSTSEC-2026-0543` (chrono), `RUSTSEC-2026-0370/0371/0372` (zvariant/zbus_names/zvariant_derive — Linux-only zbus, в Windows-граф не входят); `[output] quiet=false`. Локально `cargo audit` (установлен в `~/.cargo/bin`) — 0 vulnerabilities, 0 warnings, exit 0.
- `.github/workflows/ci.yml`: `permissions: contents: read`; действия закреплены SHA: `actions/checkout@11d5960a…` (v4.4.0), `dtolnay/rust-toolchain@e3de266d…` (branch stable на 29.12.2026, `toolchain: stable`, `components: clippy`), `Swatinem/rust-cache@d1527c8f…` (v2.9.3, peeled), `taiki-e/install-action@22bcfa50…` (v2.91.9) с `tool: cargo-audit,cargo-deny`; шаги Tests, Clippy `-D warnings`, `cargo audit`, `cargo deny check`.
- Подпись exe: `scripts/sign-release.ps1` (UTF-8 BOM для PowerShell 5.1; `-CheckOnly` проверяет окружение; `signtool sign /fd SHA256 /tr http://timestamp.digicert.com /td SHA256` с PFX из `YADIRUST_SIGN_PFX`/`YADIRUST_SIGN_PFX_PASSWORD` или `/sha1` из `YADIRUST_SIGN_THUMBPRINT`, затем `Get-AuthenticodeSignature` = Valid). Сертификата code-signing на ПК нет (в `CurrentUser\My` только Adobe/Microsoft CA) — подпись не выполнялась, релиз по-прежнему неподписанный; инструкция в `DEVELOPMENT.md` (раздел «Подпись exe»). `-CheckOnly` пройден: signtool найден (`Windows Kits 10.0.26100.0 x64`), сертификат не задан.
- Clippy (чтобы CI был зелёным): `cargo clippy --fix` + ручные правки — `store.rs` `sort_by_key(Reverse)`, `settings.rs` тест через struct update, `upload.rs` pattern `Accepted(200..=202)`, `tests/download.rs` enumerate, `tests/mailru.rs` `#[allow(dead_code)]`, `file_acl.rs` `LocalFree(sd)` без лишнего cast, `util.rs` пустая строка после doc-комментария и enumerate, `ui_detail.rs` `#[allow(clippy::too_many_arguments)]`, `main.rs` type aliases `AccountSlot`/`UploadRemoteSlot`/`PublishSlot`/`TaskOpSlot`; ещё `ui_master.rs`/`ui_detail.rs` автофиксы. `cargo clippy --workspace --all-targets -- -D warnings` — чисто.
- Тесты: `cargo test --workspace` — все зелёные (yd-app 7, yd-core 20, yd-engine 10+19+5+11, yd-service 6+6, yd-api 27+5+2, yd-cli/mcp 0). Спека: N-24. Версия остаётся 0.9.6; release-архив не пересобирался.

## 29.12.2026 — версия 0.9.6 (сессия 8, доп. 90)
- Версия воркспейса поднята 0.9.5 → **0.9.6** (по просьбе автора после аудит-фикса п.6); `Cargo.lock` обновлён.
- `CHANGELOG.md`: в конец добавлен раздел «0.9.6 — Длинные пути и длинные имена».
- Release-сборка успешна; `yadirust-cli --version` и `yadirust-mcp --version` → 0.9.6. Архив `dist/yadirust-0.9.6-win64.zip` (7 файлов, `testzip` ок); старый `yadirust-0.9.5-win64.zip` удалён; `TASKS.md`/`REQUIREMENTS.md` — имя архива обновлено.
- Git: коммит «Версия 0.9.6: длинные пути и длинные имена» и тег `v0.9.6` (фича — `1e9d7fa`).

## 29.12.2026 — аудит, п.6: длинные пути (verbatim), лимит имён под .part, коллизии без учёта регистра (сессия 8, доп. 89)
- Новый модуль `crates/yd-core/src/paths.rs` (экспорт из `yd_core`): `fs_path` — на Windows абсолютный verbatim `\\?\C:\…` / `\\?\UNC\server\share\…` с лексической нормализацией `.`/`..` (уже verbatim возвращается как есть; относительный — через `std::path::absolute`), на других ОС — без изменений; `path_key` — на Windows lower-case и `\` (ключ сравнения путей без учёта регистра); `MAX_LOCAL_NAME_UNITS = 250`, `utf16_units`, `truncate_utf16`, `truncate_name_utf16` (обрезка по единицам UTF-16 с сохранением расширения, хвостовые точки/пробелы убираются). Тесты: `fs_path_adds_verbatim_prefix`, `path_key_is_case_insensitive_on_windows`, `truncate_keeps_extension_and_utf16_limit`, `truncate_without_extension_and_trailing_dots`, `long_path_create_write_rename_roundtrip` (реальное дерево >600 UTF-16 с `create_dir_all`/write `.part`/rename/metadata/remove).
- `yd-core`: `settings.rs` (ensure_dirs, миграция legacy) и `store.rs::open` используют `fs_path`. `yd-service`: `control.rs` (create/write/read/remove) и `file_acl::restrict_to_owner` (перед SDDL). `yd-app`: `startup.rs` (логи, ротация, архив), `main.rs::open_folder` (проверка), `ui_upload.rs` (проверка `is_dir` при превью).
- `yd-engine/download.rs`: импорт `fs_path/path_key/truncate_name_utf16/truncate_utf16/utf16_units`; `sanitize_name` отключил встроенную обрезку `sanitize_filename` (резала по 255 БАЙТАМ, теряя расширение) и обрезает по 250 единицам UTF-16 с сохранением расширения; `ScanState::seen()` и `unique_local` работают с `HashSet<String>` через `path_key` (на Windows `File.mp4` + `file.mp4` → `file (1).mp4`), суффикс ` (n)` с обрезкой основы до лимита; общий `unique_local` теперь и для Яндекса (убрано дублирование), и для Mail.ru; все `create_dir_all/metadata/remove_file/rename/File::open/OpenOptions::open` для target/part через `fs_path`. `verify.rs`: `hash_file` открывает `fs_path(path)`, `verify_one` проверяет наличие через `metadata(fs_path)`. `upload.rs`: `scan_local`/`walk_dir` (metadata/read_dir через `fs_path`, в `local_abs` сохраняется обычный путь), `check_local`, `File::open` чанка — через `fs_path`. `engine.rs`: проверки `abs`, `.part` существует/удалить, `common_local_root::is_dir` — через `fs_path`.
- Манифест `longPathAware`: пробовали через winresource (`set_manifest_file`) и `/MANIFESTINPUT` — MSVC даёт `CVT1100` (дубль `MANIFEST/1`), потому что GPUI (`gpui_platform` → `gpui/windows-manifest`) уже встраивает свой манифест (`gpui.lib`, `gpui.manifest.xml`). Манифест не встраивается; длинные пути решены verbatim-префиксом на всех файловых операциях (см. `crates/yd-app/build.rs` — комментарий). Причина и ограничение зафиксированы в D-15/N-23.
- Тесты: `cargo test -p yd-core` — 20 passed (включая длинное дерево); `yd-engine` lib 10 (новые `sanitize_truncates_long_name_so_part_fits`, `unique_local_is_case_insensitive_and_keeps_name_limit`), tests/download 19, mailru 5, upload 11; `cargo test -p yd-app` — 7 passed. Спеки: D-15, U-11, N-23. Версия будет поднята до 0.9.6 отдельным коммитом.

## 29.12.2026 — версия 0.9.5 (сессия 8, доп. 88)
- Версия воркспейса поднята 0.9.4 → **0.9.5** (по просьбе автора после аудит-фикса п.5); `Cargo.lock` обновлён (добавлен `tracing-appender 0.2.6`).
- `CHANGELOG.md`: в конец добавлен раздел «0.9.5 — Журнал работы программы».
- Release-сборка успешна; `yadirust-cli --version` и `yadirust-mcp --version` → 0.9.5. Архив `dist/yadirust-0.9.5-win64.zip` (7 файлов, `testzip` ок); старый `yadirust-0.9.4-win64.zip` удалён; `TASKS.md`/`REQUIREMENTS.md` — имя архива обновлено.
- Git: коммит «Версия 0.9.5: журнал работы программы» и тег `v0.9.5` (фича — `7c77364`).

## 29.12.2026 — аудит, п.5: журнал logs\yadirust.log с суточной ротацией (сессия 8, доп. 87)
- Зависимости: в workspace `tracing-appender = "0.2"` (встал 0.2.6); в `yd-app` добавлены `tracing`, `tracing-subscriber`, `tracing-appender` (workspace).
- `crates/yd-app/src/startup.rs`: `DailyRotatingWriter` — активный файл `logs\yadirust.log` (append), ротация по локальной дате в `yadirust-YYYY-MM-DD.log`; при существующем архиве за день дописывание вместо перезаписи; `prune_log_archives` оставляет не больше 7 архивов; `rotate_stale_active` при старте архивирует активный файл от прошлого дня (по mtime), сегодняшний — дописывается; создание каталога/файла ленивое, ошибки не роняют приложение. `init_logging(&logs_dir) -> Option<WorkerGuard>`: `tracing_subscriber::fmt().with_writer(non_blocking).with_ansi(false).with_env_filter(...)`; фильтр по умолчанию `warn,yadirust=info,yd_app=info,yd_engine=info,yd_service=info,yd_api=info,yd_core=info`, `RUST_LOG` переопределяет; `try_init`, при уже установленном подписчике — `None`. Guard держится в `main` до конца.
- `crates/yd-app/src/main.rs`: `_log_guard = startup::init_logging(&paths.logs_dir())` после захвата мьютекса (второй экземпляр в журнал не пишет) и до `AppService::new`; `tracing::info!(version, "Yadirust запущен")`. Panic-хук из п.4 остаётся на `logs\crash.log`.
- Информативные события без секретов/ссылок: `yd-service` — создание/пауза/продолжение/отмена/проверка/удаление задачи (только id), публикация/снятие (id + число ссылок, без URL), подключение/отключение аккаунта (способ, без токена/логина), обновление настроек (без значений); `yd-engine::finish` — `task`, `status` завершения. Существующие `tracing::warn!` (чекпоинты, сохранение токена, контрольный сервер, папки) теперь попадают в файл.
- Тесты `startup::tests`: `tracing_writes_to_yadirust_log` (реальный `init_logging` + `tracing::info!` → строка в `yadirust.log`), `log_writer_keeps_active_name_and_rotates_by_day` (активный файл + архивация за день + новый активный), `log_archives_are_limited_to_seven` (10 архивов → 7, старые удалены). `cargo test -p yd-app` — 7 passed.
- Спека: `specs/nfr.md` новая N-22.

## 29.12.2026 — версия 0.9.4 (сессия 8, доп. 86)
- Версия воркспейса поднята 0.9.3 → **0.9.4** (по просьбе автора после аудит-фикса п.4); `Cargo.lock` обновлён.
- `CHANGELOG.md`: в конец добавлен раздел «0.9.4 — Понятные ошибки запуска и один экземпляр».
- Release-сборка успешна; `yadirust-cli --version` и `yadirust-mcp --version` → 0.9.4. Архив `dist/yadirust-0.9.4-win64.zip` (7 файлов, `testzip` ок); старый `yadirust-0.9.3-win64.zip` удалён; `TASKS.md`/`REQUIREMENTS.md` — имя архива обновлено.
- Git: коммит «Версия 0.9.4: понятные ошибки запуска и один экземпляр» и тег `v0.9.4` (фича — `b1026ac`).

## 29.12.2026 — аудит, п.4: видимые ошибки запуска в release, один экземпляр, crash.log (сессия 8, доп. 85)
- Новый модуль `crates/yd-app/src/startup.rs`: `acquire_instance` — именованный мьютекс `Local\YadirustData_<fnv64>` (FNV-1a 64 от абсолютного пути папки данных в нижнем регистре), `InstanceGuard` держит `HANDLE` до конца процесса, `Drop` → `CloseHandle`; `InstanceError::{AlreadyRunning, Os}`. `MessageBoxW` (окна ошибки/информации, `MB_OK|MB_SETFOREGROUND|MB_ICONERROR/INFORMATION`), `YADIRUST_NO_DIALOG=1` подавляет окна для автотестов. `fail_startup` — окно + запись в `logs\startup.log`; `already_running` — окно «Yadirust уже запущен» + запись; `install_panic_hook` — `logs\crash.log` (время, поток, `файл:строка:колонка`, текст паники), затем прежний хук.
- `crates/yd-app/src/main.rs`: `mod startup`; в начале `main` ставится хук паники и захватывается мьютекс до `AppService::new` (второй экземпляр выходит без касания `state.db`/`control.json`); ошибки `AppService::new`, `CreateMutexW` и сборки tokio-рантайма → окно «Ошибка запуска Yadirust» с подсказкой + `startup.log` вместо беззвучного `eprintln!`; ошибка контрольного API пишется в `startup.log` + stderr (GUI продолжает работу). `logs_dir` сохраняется до передачи `paths` в `AppService::new`.
- `crates/yd-app/Cargo.toml`: `windows-sys 0.61` (cfg windows) с фичами `Win32_Foundation`, `Win32_System_Threading`, `Win32_UI_WindowsAndMessaging`; `Cargo.lock` обновлён.
- Тесты (`crates/yd-app/src/startup.rs`): `single_instance_mutex_is_exclusive_per_data_dir` (второй захват → `AlreadyRunning`, после Drop — снова свободен), `mutex_name_ignores_windows_case`, `startup_and_panic_logs_are_written` (startup.log и crash.log). `cargo test -p yd-app` — 4 passed (включая старый util-тест); `cargo check --workspace --all-targets` чистый.
- Спеки: `specs/nfr.md` (N-18 дополнено мьютексом/окном, новая N-21). Версия остаётся 0.9.3; release-архив не пересобирался.

## 29.12.2026 — версия 0.9.3 (сессия 8, доп. 84)
- Версия воркспейса поднята 0.9.2 → **0.9.3** (по просьбе автора после аудит-фикса п.3); `Cargo.lock` обновлён.
- `CHANGELOG.md`: в конец добавлен раздел «0.9.3 — Надёжная выгрузка больших файлов» (чанки с докачкой, проверка размера/md5 на Диске с ожиданием 202, сверка размера/mtime локального файла).
- Release-сборка успешна; `yadirust-cli --version` и `yadirust-mcp --version` → 0.9.3. Архив `dist/yadirust-0.9.3-win64.zip` (7 файлов, `testzip` ок); старый `yadirust-0.9.2-win64.zip` удалён; `TASKS.md`/`REQUIREMENTS.md` — имя архива обновлено.
- Git: коммит «Версия 0.9.3: надёжная выгрузка больших файлов» и тег `v0.9.3` (фича — `fe63b2f`).

## 29.12.2026 — аудит, п.3: докачка выгрузки чанками, сверка локального файла и результата на Диске (сессия 8, доп. 83)
- `yd-api::client`: `upload_put_chunk(href, offset, len, total, ranged, body)` — `PUT` части файла с `Content-Length` и `Content-Range: bytes start-end/total`, возвращает HTTP-код успеха (200/201/202); `upload_put` — обёртка без диапазона; `resource_size_md5(path)` — `GET /v1/disk/resources?path=&fields=size,md5`. Тест `upload_put_chunk_sends_content_range_and_returns_202`.
- `yd-core::FileEntry` + `yd-engine::FileSlot`: новое опциональное поле `local_mtime_ms` (`#[serde(default)]`, JSON-совместимо со старыми базами); `upload::LocalFile` + `scan_local`/`walk_dir` сохраняют mtime; `upload_coordinator` пишет его в `FileEntry`; все литералы обновлены.
- `yd-engine::EngineConfig`: `upload_chunk_bytes` (по умолчанию 16 МиБ); тесты выгрузки используют 4096 Б, чтобы гонять чанки.
- `yd-engine::upload`: полностью переписан `upload_one` — локальный MD5 (`hash_file` в `spawn_blocking` с отменой), сверка размера/mtime перед началом и каждым чанком (`check_local`), чанки по `upload_chunk_bytes` с `Content-Range` (файл ≤ чанка — один PUT без заголовка), `send_chunk` в `tokio::select!` с отменой; 200/201/202 — принято; ретрай только текущего чанка по той же ссылке (backoff/`Retry-After`), счётчик сбоев сбрасывается успешным чанком; 403/404/410/412 или ссылка старше 25 мин → новая ссылка и старт с нуля (лимит `retries` перезапусков); после всех чанков `verify_uploaded` — `GET fields=size,md5` с повторами (ожидание после 202), сравнение размера и md5 без учёта регистра; ошибка → `Failed` («проверка на Диске…»). Прогресс: `set_file_progress` к подтверждённым байтам, стрим чанка добавляет отправляемое.
- Мок `yd-engine/tests/upload.rs`: чанки по `Content-Range` (202 промежуточные, 201 финальный, 412 при неверном диапазоне), `GET /v1/disk/resources` с `size,md5` (счётчик запросов, 404 «ещё не перенесён», порча md5), `put_log`, `fail_ranges`, `fail_412`, `stale_hrefs`, `accepted_202`; `mock_server` в `yd-service/tests/control_api.rs` отдаёт `size,md5` из `uploaded`. Тест `retries_on_503_and_expired_href` теперь ждёт 1 успешный href (повтор PUT идёт по той же ссылке).
- Новые тесты выгрузки (11 в файле): `resumes_upload_from_failed_chunk_with_content_range` (offset 4096 повторён, чанк 0 не перекачан), `stale_upload_link_refreshes_and_restarts_chunked_upload` (403 → новая ссылка, рестарт с нуля), `content_range_412_restarts_upload_from_zero`, `accepted_202_waits_for_disk_metadata` (2×404, затем метаданные), `upload_verification_detects_wrong_md5` (Failed, 3 GET), `local_file_change_between_attempts_fails_upload` (файл изменён между попытками — Failed без повторной отправки). Все тесты зелёные: yd-core 15, yd-api 27+5+2, yd-engine 8+19+5+11, yd-service 6+6; `cargo check --workspace --all-targets` чистый (кроме старого warning в tests/mailru.rs).
- Спеки: `specs/upload.md` (U-5 переписана, новая U-10; шапка области). Версия остаётся 0.9.2; release-архив не пересобирался.

## 29.12.2026 — версия 0.9.2 (сессия 8, доп. 82)
- Версия воркспейса поднята 0.9.1 → **0.9.2** (по просьбе автора после аудит-фикса п.2); `Cargo.lock` обновлён.
- `CHANGELOG.md`: в конец добавлен раздел «0.9.2 — Очередь задач и лимит нагрузок» (2 активные задачи / очередь, общий лимит передач, защита от столкновений `.part`).
- Release-сборка успешна; `yadirust-cli --version` и `yadirust-mcp --version` → 0.9.2. Архив `dist/yadirust-0.9.2-win64.zip` (19.99 МБ, 7 файлов, `testzip` ок); старый `yadirust-0.9.1-win64.zip` удалён; `TASKS.md`/`REQUIREMENTS.md` — имя архива обновлено.
- Git: коммит «Версия 0.9.2: очередь задач, общий лимит передач и блокировка путей» и тег `v0.9.2` (фича — `55b2548`).

## 29.12.2026 — аудит, п.2: очередь задач, общий лимит передач и блокировка путей (сессия 8, доп. 81)
- Новый модуль `yd-engine::limits`: `TransferLimiter` (общий лимит одновременных передач файлов, FIFO-очередь с тикетами, `set_limit` на лету, отмена через `CancellationToken`) и `PathLocks` (`Weak`-таблица асинхронных блокировок по нормализованному абсолютному пути; Windows — нижний регистр).
- `yd-engine::engine`: в `Engine` добавлены `transfer`, `path_locks`, `task_slots: Semaphore(MAX_ACTIVE_TASKS=2)`; `set_concurrency` теперь сразу меняет и общий лимит передач; `acquire_task_slot` + `run_download`/`run_upload` берут слот активной задачи (FIFO), при паузе/отмене до старта — сразу `finish(Paused/Canceled)`; `start_download`/`start_upload` создают рантайм сразу в `Queued` (обход начнётся после получения слота); `start_verify` для `Queued`-рантайма — no-op; `acquire_transfer`/`path_lock` для воркеров.
- `yd-engine::download::worker_loop`: перед файлом — блокировка локального пути целиком (`dest_dir.join(local_rel)`), затем общее разрешение на передачу; `upload::worker_loop` — то же на читаемый локальный файл. Порядок «блокировка пути → лимит передач» исключает взаимоблокировки.
- GUI `ui_settings`: текст подсказки и журнал «Одновременные загрузки» — теперь честно про общий лимит всех задач, очередь (не больше 2 активных задач) и действие сразу.
- Тесты (`yd-engine/tests/download.rs`, 19 в файле): `global_transfer_limit_shared_across_tasks` (2 задачи × 4 воркера, общий лимит 3, max_inflight ≤ 3 и ≥ 2), `task_queue_limits_active_tasks` (3 задачи: третья `Queued`, её файлы ещё не обходятся, затем все Completed), `same_destination_tasks_do_not_collide` (две задачи в одну папку: каждый файл запрошен ровно 1 раз, содержимое целое, `.part` нет, обе Completed). Все тесты затронутых крейтов зелёные (yd-core 15, yd-api 26+5+2, yd-engine 8+19+5+5, yd-service 6+6).
- Спеки: `download.md` (D-14), `engine-states.md` (E-3, E-5, E-8, E-10, новая E-12), `settings.md` (S-1, S-2), `ui.md` (UI-7), `nfr.md` (N-20). Версия остаётся 0.9.1; release-архив не пересобирался.

## 29.12.2026 — версия 0.9.1 (сессия 8, доп. 80)
- Версия воркспейса поднята 0.9.0 → **0.9.1** (по просьбе автора после аудит-фикса п.1); `Cargo.lock` обновлён.
- `CHANGELOG.md`: добавлен раздел «0.9.1 — Устойчивый обход больших ссылок» в конец (история в файле идёт от 0.1.0 к новым версиям).
- Release-сборка `cargo build --release -p yd-app -p yd-cli -p yd-mcp` успешна; `yadirust-cli --version` и `yadirust-mcp --version` → 0.9.1. Архив `dist/yadirust-0.9.1-win64.zip` (19.97 МБ, 7 файлов, `testzip` ок); старый `yadirust-0.9.0-win64.zip` удалён. `TASKS.md`/`REQUIREMENTS.md` — имя архива обновлено.
- Git: коммит «Версия 0.9.1: устойчивый обход ссылок (ретраи листинга, чекпоинт обхода)» и тег `v0.9.1`.

## 29.12.2026 — аудит, п.1: устойчивый обход ссылки и чекпоинт обхода (сессия 8, доп. 79)
- `yd-api`: `ApiError::Api` получил поле `retry_after: Option<u64>` (`ApiError::retry_after()`), `DiskClient` (`parse`/`upload_put`/`unpublish`/`create_folder`) и `MailRuClient::get_json` сохраняют `Retry-After` из ответа; конструкторы в `netcheck`/`update`/`service` обновлены; тесты `retryable_on_429_and_5xx` (клиент), `retry_after_header_is_exposed` (Mail.ru).
- `yd-core`: таблица `scan_checkpoints` (task_id → JSON состояния обхода; `Store::{set,get,delete}_scan_checkpoint`, удаляется в `delete_task`); тест `scan_checkpoint_roundtrip_and_delete_task_cleans`.
- `yd-engine::download`: `ScanState`/`ScanFolder` (сериализуемое состояние BFS: корень, очередь папок со смещением, найденные файлы) + `retry_listing` (сетевые сбои/429/5xx до `config.retries`, backoff или `Retry-After` ≤ 300 с, сон с отменой) + `save_scan_checkpoint` (spawn_blocking; каждые ~10 с, а также при ошибке и отмене/паузе). `scan_public`/`scan_mailru` переписаны на `ScanState`: при продолжении не перечитывают корень и начинаются с сохранённых папки и `offset`; пагинация Mail.ru завершается пустой страницей, а не `total=0` после первой страницы.
- `yd-engine::engine`: `download_coordinator` читает чекпоинт (битый — удаляется с warn), передаёт в скан; после записи списка файлов чекпоинт удаляется; `start_download` удаляет устаревший чекпоинт, если список файлов уже есть; `finish` (ветка `is_removed`) чистит чекпоинт, если задачу удалили во время обхода.
- Тесты движка: `listing_retries_on_503_and_honors_retry_after` (страница offset=2 один раз 503 + `Retry-After: 1`; обход завершён, пауза ≥ 0.9 с, страница запрошена дважды), `scan_failure_saves_checkpoint_and_resume_continues_from_offset` (сбой на offset=2 → Failed + чекпоинт; после снятия сбоя Resume первым запросом идёт offset=2, файлы скачаны, чекпоинт удалён). Все тесты зелёные (yd-core 15, yd-api 26+5+2, yd-engine 8+16+5+5, yd-service 6+6).
- Спеки: `specs/download.md` (D-4, D-10), `engine-states.md` (E-9), `settings.md` (S-4 таблица `scan_checkpoints`), `nfr.md` (N-14). Версия остаётся 0.9.0; архив не пересобирался.

## 29.12.2026 — пользовательский CHANGELOG восстановлен по всей истории (сессия 8, доп. 78)
- `CHANGELOG.md` переписан по всей истории (129 коммитов) в 11 разделов: 0.1.0 (ядро, Яндекс + CLI/MCP), 0.1.1 (Mail.ru), 0.2.0 (первое окно, подключение, имя Yadirust), 0.3.0 (аккаунт, портативность, фикс коротких ссылок), 0.4.0 (редизайн C, единицы/скорость, журнал, пауза в списке, verify-only), 0.5.0 (выгрузка + окно/drag-n-drop/браузер папок), 0.5.1 (фиксы выгрузки, ПКМ-меню), 0.6.0 (публичные ссылки), 0.7.0 (вход по коду, инструкция), 0.8.0 (выбор файлов, дерево, ссылки между перезапусками, иконка), 0.8.1 (обновления с GitHub), 0.9.0 (безопасность, масштаб, настройка потоков, yadirust-cli, GUI без консоли, README) + «Ограничения 0.9.0»; список согласован с автором. Текущая версия в Cargo.toml остаётся 0.9.0; архив `dist/yadirust-0.9.0-win64.zip` пересобран с новым CHANGELOG.

## 28.12.2026 — слой спецификаций specs/ и чистка дрейфа требований (сессия 8, доп. 77)
- Аудит «спек»: каталога спецификаций не было, документы были журналом решений/чек-листом с дрейфом (REQUIREMENTS: Mail.ru «делать ли», client_id «позже», иконка; TASKS: device flow `[ ]`, MCP «14 инструментов `[~]`», release `[ ]`, `yadisk.exe`/`yd`; PLAN: `yadisk.exe`).
- Создан `specs/` (коммит со specs): `README.md` (правила, ID, шаблон), `download.md` (D-1…D-13: ссылки Яндекса/Mail.ru, обход/имена, href/докачка/хэши/ретраи, пропуск файлов), `upload.md` (U-1…U-9: токен, дерево, 409→AlreadyExists, публикация/снятие), `engine-states.md` (E-1…E-11: статусы, пауза/возобновление/отмена/удаление, verify-only, восстановление, события), `settings.md` (S-1…S-8: таблица умолчаний, схемы, redb-таблицы, секреты в keyring, ACL, портативность), `local-api.md` (A-1…A-6: 401/Bearer, конверт ошибок, все маршруты /api/v1, окно TaskDetail), `mcp.md` (M-1…M-5: 17 инструментов, чего нет), `ui.md` (UI-1…UI-11), `nfr.md` (N-1…N-19: масштаб, безопасность, надёжность, ограничения). У каждого пункта — проверка (имя теста/команда/вручную).
- Актуализация: `REQUIREMENTS.md` переписан в продуктовые требования REQ-1…REQ-20 + OPEN-1…OPEN-4 (открыто: автозапуск GUI из MCP, cargo audit в CI, публикация релиза на GitHub; отложено: синхронизация); `TASKS.md` — сняты `[~]`/`[ ]` с выполненного (GUI, device flow, MCP 17 + E2E, примеры 13, release-сборка), добавлен пункт публикации релиза на GitHub и раздел «13. Спецификации», исправлены команды CLI; `PLAN.md` — имена `yadirust.exe`/`yadirust-mcp.exe`; `DEVELOPMENT.md` — ссылка на specs.

## 28.12.2026 — README очищен от разработческой части (сессия 8, доп. 76)
- Из `README.md` убран раздел «Документация для разработки» (IDEA/REQUIREMENTS/PLAN/TASKS/PROGRESS) — пользовательский README только про программу. Для разработки отдельный файл `DEVELOPMENT.md`: документы проекта, сборка/архив, таблица крейтов, бинари. Архив `dist/yadirust-0.9.0-win64.zip` пересобран с чистым README (DEVELOPMENT.md в архив не кладётся).

## 28.12.2026 — окно GUI в release без консоли (сессия 8, доп. 75)
- `crates/yd-app/src/main.rs`: `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]` — release-`yadirust.exe` теперь PE-подсистема GUI (2), консольное окно рядом с приложением больше не открывается; в debug консоль оставлена для логов. Проверено заголовком PE: release=2, debug=3; release пересобран, архив `dist/yadirust-0.9.0-win64.zip` обновлён.

## 28.12.2026 — настройка «Одновременные загрузки» в GUI с подсказкой (сессия 8, доп. 74)
- `yd-app`: в «Настройках» новая секция «Одновременные загрузки» (перед «Целостность файлов»): поле `conc_input` (96 px, Enter = «Сохранить»), кнопка «Сохранить», подпись «сейчас: N (допустимо 1–128)»; при наведении на строку (`id("conc-row")`, `conc_hover`) — всплывающая подсказка (560 px, `bottom(36)`): 16 оптимально для быстрого интернета и SSD/NVMe; 4–8 — для HDD или таймаутов/429; больше 16 смысла нет; действует на новые и возобновлённые задачи. `Root`: поля `conc_input`, `concurrency_setting`, `conc_hover`, `apply_concurrency` (валидация 1..=128 → `SettingsPatch{concurrency}` в фоне, итог в журнал), значение обновляется в `refresh`.
- Движок/сервис: `Engine.default_concurrency: AtomicUsize` (`Engine::concurrency()/set_concurrency(n)`; три места `unwrap_or(self.config.concurrency)` → `self.concurrency()`), `AppService::update_settings` вызывает `engine.set_concurrency(cur.concurrency)` после сохранения — меняется на лету (новые/возобновлённые задачи), тест в `settings_persist_and_default_dir_applies` (`svc.engine().concurrency() == 4`).
- README/CHANGELOG обновлены («меняется в Настройки → Одновременные загрузки, там же подсказка»). Тесты воркспейса зелёные; GUI пересобран и перезапущен (PID 38332), живьём `yadirust-cli settings --concurrency 12` → `status` показывает «одновременных загрузок: 12», вернул 16.

## 28.12.2026 — README для пользователей (сессия 8, доп. 73)
- `README.md` переписан под обычных пользователей (был список крейтов для разработки): что за программа, возможности (скачивание, выгрузка, публикация, аккаунт/вход по коду, дерево и «не скачивать», докачка, хэши), как запустить и где данные (`state.db`, `control.json`, `YADIRUST_DATA_DIR`, портативность), состав архива (yadirust.exe / yadirust-cli.exe / yadirust-mcp.exe), раздел для продвинутых (CLI-команды, 17 MCP-инструментов — без `yd_publish`, публикация в GUI/CLI), требования, ссылки на доки разработки. Коммит `6dac3e4`; архив `dist/yadirust-0.9.0-win64.zip` пересобран с новым README.

## 28.12.2026 — CLI переименован: yd.exe → yadirust-cli.exe; чистка CHANGELOG (сессия 8, доп. 72)
- `yd-cli`: `[[bin]] name = "yadirust-cli"` (`crates/yd-cli/Cargo.toml`), clap `name = "yadirust-cli"`; подсказки/комментарии (`yd login`, `yd task`) и доки (`README.md`, `PLAN.md`, `TASKS.md`, `docs/mcp-examples.md`, `docs/ui-kit.md`) обновлены; старые записи PROGRESS и упоминания в скилле — исторические (`yd` там = `yadirust-cli`). Команды и поведение не изменились.
- `CHANGELOG.md`: убрана строка «Синхронизации папок нет (планируется после релиза)»; `CLI yd` → `CLI yadirust-cli`.
- Собрано: debug `target/debug/yadirust-cli.exe` (старый `yd.exe` удалён), GUI PID 62336; живьём `yadirust-cli status/list` работают. Release и архив `dist/yadirust-0.9.0-win64.zip` пересобраны (yadirust.exe, yadirust-mcp.exe, yadirust-cli.exe, README, CHANGELOG, LICENSE, docs/mcp-examples.md), `yadirust-cli --version` → 0.9.0, zip проверен.

## 28.12.2026 — безопасность: находки 1–4 аудита (сессия 8, доп. 71)
- **Client secret → диспетчер учётных данных Windows** (`5047c89`): `account::{load,save,delete}_secret` (запись `yandex-oauth-client-secret` рядом с токеном). `AppSettings.oauth_client_secret` — `#[serde(default, skip_serializing)]`: в `state.db` больше не пишется; при старте старая запись из базы переносится в хранилище и стирается из настроек, затем `Store::compact()` (redb `CompactionMode::Maximum` до `Ok(false)`) переписывает файл базы без остатка секрета в освободившихся страницах (живьём: 159 744 → 57 344 Б, вхождений `oauth_client_secret` в state.db 0). `update_settings` сохраняет секрет в хранилище ДО правки остальных полей (ошибка хранилища → настройки не меняются, 400); `dev`-тесты (`persist_token=false`) — только память. Текст в справке GUI обновлён («хранится в диспетчере учётных данных Windows»). Живьём: секрет перенесён, `yd settings` → «OAuth секрет: задан», вход по коду/аккаунт работают, `cmdkey /list` показывает обе записи.
- **ACL на control.json и state.db** (`5047c89`): `yd-service/src/file_acl.rs` — Windows DACL `D:P(A;;FA;;;OW)(A;;FA;;;SY)(A;;FA;;;BA)` через `ConvertStringSecurityDescriptorToSecurityDescriptorW` + `SetNamedSecurityInfoW` (windows-sys 0.61, only cfg(windows), best-effort); вызывается в `write_control_info` и после `Store::open`. Живьём `icacls`: владелец/СИСТЕМА/Администраторы (F), наследуемые Users убраны.
- **CLI без секрета в argv** (`24bb7a9`): `yd settings --oauth-client-secret-stdin` (читает строку из stdin; пустая строка очищает) и `--clear-oauth-client-secret`; старый `--oauth-client-secret <значение>` удалён.
- **Сеть** (`6d48b66`): `DEFAULT_READ_TIMEOUT = 60 с` в `reqwest::Client` (DiskClient и MailRuClient) — `.read_timeout()` рвёт зависший поток/ответ ошибкой, движок делает ретрай; тест `client::stall_tests::stalled_response_body_times_out` (сырой TCP-сервер: заголовки + кусок тела + молчание → ошибка чтения по таймауту). Mail.ru `file_url` — `force_https` поднимает `http://` ответа API до `https://` (только при https-базе клиента; http-моки в тестах не переписываются), тест `file_url_base_is_upgraded_to_https`.
- Все тесты воркспейса зелёные (yd-api 26+4+2, yd-app 1, yd-core 14, yd-engine 8+14+5+5, yd-service 6+6). GUI пересобран и перезапущен (PID 18372, 0.9.0); версия не менялась, архив `dist/…zip` собран до этих правок.

## 28.12.2026 — мелкие долги аудита: Skipped/AlreadyExists, O(D²) дерева, версия схемы (сессия 8, доп. 70)
- `FileStatus::AlreadyExists` (`3ef0a7d`): у выгрузки конфликт 409 (`overwrite=false`) теперь `AlreadyExists` (считается готовым: очередь/итоги/`done_files`/«не выгружено»), `Skipped` — только «не скачивать» у скачивания. `recover_on_startup` мигрирует старые записи: `Skipped` у задач выгрузки → `AlreadyExists`. GUI: подпись «уже на Диске», приглушённый цвет; тест выгрузки обновлён.
- `build_file_rows` (`f7ce81e`): `BTreeSet` вместо `Vec::contains` и сборка `files`-поддеревьев снизу вверх по дереву папок — O(D+F) вместо O(D²) на кадр; тест `util::tests::file_rows_tree_order_depth_and_collapse` (порядок, глубины, сворачивание, плоская выгрузка). В тесте `yd-app` импорт `FileStatus` явный, а не через `prelude::*` (glob приносит макрос `test` из gpui и `#[test]` уходит в рекурсию).
- Версия схемы: `Store::open` пишет/проверяет `db_schema_version` (`DB_SCHEMA_VERSION = 1`, ключ в `settings`) — база от более новой версии не открывается (`CoreError::InvalidInput`); `AppSettings.schema_version` (`SETTINGS_SCHEMA_VERSION = 1`, serde default = 1) — настройки от более новой версии отклоняются в `AppService::with_options`. Тесты: `schema_version_is_recorded_and_newer_db_is_refused`, `newer_settings_schema_is_refused`.
- Все тесты воркспейса зелёные (yd-api 24+4+2, yd-app 1, yd-core 14, yd-engine 8+14+5+5, yd-service 5+6). GUI/CLI/MCP пересобраны, GUI перезапущен (PID 63396, 0.9.0) на существующей базе — схема проставилась. Версия не менялась.

## 28.12.2026 — аудит: распил монолита `yd-app/src/main.rs` на модули (сессия 8, доп. 69)
- Было: `main.rs` 5664 строки, 58 методов `impl Root` в одном файле. Стало (без изменения логики, только перенос кода + `pub(crate)` для полей/методов):
  `main.rs` (ядро: `Root`, `new`, `refresh`, действия/слоты, скорости, навигация, публикация, `impl Render`, `main`) ≈1200 строк; `theme.rs` (Pal, палитра, `override_palette`, цвета статусов); `util.rs` (`fmt_gb`/`human_bytes`/`ellipsize_start`/`now_ms`, подписи задач, дерево `build_file_rows`/`FileListRow`/`common_root`, SVG-иконки, `LogEntry`, `SpeedCalc`/`FileSpeed`/`PickKind`); `snapshot.rs` (`TaskFlags`, `UiSnapshot`, `DETAIL_WINDOW*`, `snapshot_loop`); `ui_chrome.rs` (`render_header`, `render_log`); `ui_master.rs` (`render_master`); `ui_detail.rs` (`render_detail`, `render_actions`); `ui_modals.rs` (`render_confirm`, `render_offline_help`, `render_help_modal`); `ui_settings.rs` (настройки + обработчики аккаунта/обновлений/целостности); `ui_upload.rs` (окно выгрузки + обработчики).
- Общий `mod prelude` в `main.rs` — все внешние `use`; UI-модули подключают `crate::prelude::*`, `crate::theme::*`, `crate::util::*`/`crate::snapshot::*`, `crate::Root` (лишние glob-импорты убраны).
- `cargo check -p yd-app` без предупреждений; GUI/CLI/MCP пересобраны, GUI перезапущен (PID 49100, 0.9.0), список задач на месте. Версия не менялась. Остались мелкие долги: перегруженный смысл `FileStatus::Skipped` (скачивание/выгрузка 409), O(D²) в `build_file_rows`, версия схемы настроек/БД.

## 28.12.2026 — аудит: GUI-снимки по событиям движка вместо опроса 250 мс + CI (сессия 8, доп. 68)
- `snapshot_loop` больше не просыпается каждые 250 мс: ждёт событие движка `EngineEvent` (`svc.engine().subscribe()` через `rt.block_on(select!)`), будильник из UI (`tokio::sync::mpsc::UnboundedSender`, `snap_tx`) или таймаут-подстраховку (500 мс при активных задачах, 2 с в покое); частые события склеиваются (не чаще ~7 раз/с, 150 мс). `Runtime`-хендл передан в поток снимков.
- `.github/workflows/ci.yml`: `cargo test --workspace` + `cargo clippy --workspace --all-targets` на windows-latest (push/pull_request). GUI пересобран (PID 4288, 0.9.0); версия не менялась.

## 28.12.2026 — аудит: блокирующие записи redb и I/O вынесены из async-потоков движка (сессия 8, доп. 67)
- `Store::upsert_files_relaxed` — коммит с `Durability::None` (без fsync) для частых чекпоинтов прогресса; `flush_dirty` движка пишет через него. На диск данные попадают со следующим durable-коммитом (сводка задачи раз в секунду, пауза/финиш). Новый вариант `CoreError::Durability` (ошибка `set_durability`).
- `ticker_loop`: `flush_dirty` и `upsert_task` (снимок) выполняются в `tokio::task::spawn_blocking` — fsync не блокирует async-воркеры, где идут 16 загрузок и потоковое хэширование. (Сам `h.update` в poll скачивания остался; его разгружают увеличенные воркеры.)
- GUI: tokio-рантайм `worker_threads` 2 → `available_parallelism().clamp(4, 8)`; `set_files_skipped`/`unskip_all` из GUI — в `spawn_blocking` (чтение/запись redb не в async-потоке) + будильник снимка.
- Тест `relaxed_upsert_merges_and_persists` (yd-core: 13). Все тесты зелёные; GUI пересобран (PID 62456, 0.9.0); версия не менялась.

## 28.12.2026 — аудит: окно файлов задачи (пагинация) и счётчики пропущенных (сессия 8, доп. 66)
- `Store`: `files_count` (подсчёт ключей диапазона без разбора JSON) и `files_page(task, offset, limit)` (пропуск ключей без парсинга, читается только окно).
- `Engine`: `files_total`, `files_page` (активная задача — из слотов, иначе Store), `unskip_all_files` («Все» — индексы ищет движок), `repair_skipped_counters` (разовый пересчёт у старых задач).
- `Task`: поля `skipped_files`/`skipped_bytes` (serde default; пропущенные не входят в `total_files`/`total_bytes`); ведутся в `TaskRuntime` (атомики) и пересчитываются в `set_files_skipped` (активная/неактивная ветки), `start_download` (резюм), после скана — 0; сохраняются в `snapshot()`.
- API: `TaskDetail` получил `total`/`offset`/`limit` (serde default); `AppService::task_detail_page(id, only_failed, offset, limit)` (`limit=0` — весь список; `task_detail` = страница 0/0), `unskip_all_files`, `repair_skipped_counters`; `GET /api/v1/tasks/{id}?offset=&limit=` (окно; `only_failed` — фильтр); `ControlClient::get_task_page`; CLI `yd task --offset --limit` (+ строка «Показаны файлы a–b из N»).
- GUI: поток снимков запрашивает `task_detail_page(id,false,0,window)` (окно `DETAIL_WINDOW=400`, «Показать ещё» +400 до 4000 ⇒ `detail_window`/`window_shared`), флаги ПКМ-меню — O(1) по счётчикам (`has_done = done_files>0`, `can_resume = Completed && done_files<total_files`); панель «Скачивать: live из all · байты» — по `skipped_files`/`skipped_bytes` задачи, «Все» → `unskip_all`; при старте в фоне — `repair_skipped_counters` для старых задач.
- Тесты: store `files_page_and_count`, service `task_detail_page_returns_window_and_total`, движок — проверки `skipped_files/bytes` в `skip_file_then_enable_back_after_completion`; поправлен wiremock-тест `update.rs` (User-Agent с версией из `CARGO_PKG_VERSION` вместо зашитой 0.1.0). Всё зелёное; GUI пересобран (PID 47936); живьём `yd task <id> --offset 3 --limit 2` → «Показаны файлы 4–5 из 14». Версия не менялась (0.9.0).

## 28.12.2026 — аудит: диапазонный доступ к файлам задачи в redb вместо скана всей таблицы (сессия 8, доп. 65)
- `yd-core/src/store.rs`: `task_file_bounds(task_id)` → `("task_id:", "task_id;")` (`:`=0x3A, `;`=0x3B — эксклюзивная верхняя граница); `list_files`, `replace_files`, `clear_files`, `delete_task` читают/удаляют ключи `FILES` через `table.range(lo..hi)` вместо `table.iter()` + `starts_with` — стоимость чтения файлов задачи больше не зависит от размера всей базы (важно для сотен тысяч файлов). Соседние id (`t1`/`t10`/`t1x`) не задеваются.
- Тест `files_of_other_tasks_are_not_touched` (yd-core: 11 тестов); движок/сервис зелёные (yd-engine 8+14+5+5, yd-service 3+6). GUI/CLI/MCP пересобраны, GUI перезапущен (PID 56328, 0.9.0). Версия не менялась.

## 28.12.2026 — аудит: убрано блокирующее чтение redb с UI-потока GUI (сессия 8, доп. 64)
- Добавлен фоновый поток снимков `snapshot_loop` (`std::thread` + канал-будильник `snap_tx`, таймаут 250 мс): читает `AppService::list_tasks`, `task_detail(выбранной)` и флаги для ПКМ-меню, кладёт `UiSnapshot { tasks, selected, detail, flags }` в `snap_slot`; `selected_shared` — выбор, обновляется из UI (`sync_selected_and_wake`). Флаги `has_done`/`can_resume` для Completed-скачиваний считаются там же и кэшируются по `(done_files, total_files)`.
- `Root::refresh()` больше не вызывает `list_tasks()`/`task_detail()` — только забирает готовый снимок из `snap_slot` (и применяет detail, если `snap.selected == self.selected`). `select()`: `detail = None`, будит поток и делает ранний `refresh` через 30 мс; `act()` будит поток снимков после действий; `render_detail` при выбранной задаче без детали показывает «Загрузка…».
- ПКМ-меню задачи: `has_done`/`can_resume` берутся из `task_flags` (снимок), синхронный `svc.task_detail` в UI-потоке убран (`m_svc` удалён). Версия осталась 0.9.0 (архив `dist/yadirust-0.9.0-win64.zip` собран до этой правки). GUI пересобран (PID 38768).

## 28.12.2026 — версия 0.9.0, CHANGELOG для пользователей (сессия 8, доп. 63)
- Версия воркспейса поднята `0.1.0` → `0.9.0` (`Cargo.toml`, `Cargo.lock`), без публикации на GitHub.
- `CHANGELOG.md` (по-русски, для пользователей): 0.9.0 — первый предрелиз, разделы «Скачивание», «Выгрузка на свой Диск», «Аккаунт», «Программа», «Ограничения 0.9.0». Ссылка из `README.md`; `dist/` в `.gitignore`.
- Release-сборка: `cargo build --release -p yd-app -p yd-cli -p yd-mcp`; архив `dist/yadirust-0.9.0-win64.zip` (yadirust.exe, yadirust-mcp.exe, yd.exe, README.md, CHANGELOG.md, LICENSE).

## 28.12.2026 — аудит: утечка client secret через API/MCP исправлена (сессия 8, доп. 63а)
- `SettingsResponse.oauth_client_secret_set: bool` (признак); `AppService::settings_view` вырезает `oauth_client_secret` из настроек во всех ответах API (`settings_response`, `update_settings`) — в GET/PATCH `/api/v1/settings` и в MCP `yd_get_settings` секрета больше нет, только «задан/не задан». Внутри сервиса секрет сохранён (им пользуется вход по коду), в redb пишется как раньше. CLI `yd settings` использует признак. Тест `settings_api_does_not_leak_oauth_secret` (в т.ч. проверка сырого JSON).

## 28.12.2026 — проверка обновлений на GitHub Releases (сессия 8, доп. 62)
- `yd-api::update` (`UpdateClient`, `ReleaseInfo`, `is_newer`/`parse_version`/`normalize_version`, `GITHUB_REPO = "redgitor/yadirust"`): `GET https://api.github.com/repos/redgitor/yadirust/releases/latest` без токена, `User-Agent: Yadirust/<версия>`; 404 → «на GitHub ещё нет опубликованных релизов», 403/429 → лимит запросов. 4 теста (wiremock).
- Настройки: `AppSettings.check_updates_on_start` (по умолчанию вкл.), `last_update_check` (мс Unix, автопроверка не чаще раза в сутки); `SettingsPatch.check_updates_on_start`; `CoreError::GitHub` (префикс «GitHub:»).
- Сервис/API: `AppService::check_updates()` (→ `UpdateStatus{current, latest, has_update, url, notes, published_at, checked_at, assets}`, пишет `last_update_check`), `set_update_base` (для тестов), `GET /api/v1/updates`, `ControlClient::check_updates`; тест `update_check_via_control_api`.
- CLI: `yd update-check`; `yd settings --check-updates on|off`. MCP: `yd_check_updates` (17 инструментов).
- GUI: в «Настройках» секция «Обновления» — кнопка «Проверить обновления», строка итога (последняя версия / доступна новая / ошибка), ссылка «Открыть страницу релиза» (при наличии обновления), чекбокс «Проверять обновления при запуске (не чаще раза в сутки)». Автопроверка при запуске: если галка включена и с `last_update_check` прошло > 24 ч — фоновая проверка, итог в журнал (при наличии обновления — «Доступно обновление X: <url>»). Живьём: `yd update-check` → 502 `update_check_failed` «GitHub: на GitHub ещё нет опубликованных релизов» (репозиторий создан, релизов ещё нет — ожидаемо). GUI пересобран (PID 39232).

## 28.12.2026 — логотип в шапке: крупный кроп «арта» (assets/logo.png) (сессия 8, доп. 61)
- В иконке 512×512 арт (краб+облако) занимает ~55% плитки — в 36 px был неразборчив. Для шапки сделан `assets/logo.png` (96×96): из `icon.png` вырезан центр с артом (кроп 16.5%..83.5% × 14.5%..84.5%) — тот же тёмный фон, скругление 9 px, но рисунок крупнее. `icon_image()` в шапке грузит `logo.png`; окно/таскбар и `.exe` по-прежнему `icon.png`/`icon.ico`. GUI пересобран (PID 4412). Коммит da63d03 (иконка/36px) + этот.

## 28.12.2026 — логотип в шапке окна: картинка вместо буквы «Y»; иконка в окне и .exe (сессия 8, доп. 60)
- Кадрирование иконки: точная граница тёмной плитки 136..888 (раньше кроп захватывал 1–6 px тени справа/снизу — светлая полоса); скруглённый квадрат с отступом 1 px, радиус 160/752 → `assets/icon.png` (512), `icon-256.png`, `icon.ico`.
- `yd-app`: зависимость `image` (png) — `app_icon()` → `WindowOptions.icon` (иконка окна/панели задач); `icon_image()` (gpui `Image::from_bytes` из `assets/icon.png`) — логотип в шапке вместо квадрата с буквой «Y», размер 36×36 (было 28); `crates/yd-app/build.rs` + `winresource` встраивает `assets/icon.ico` в ресурсы `yadirust.exe`. GUI пересобран (PID 63176).

## 28.12.2026 — иконка программы из LOGO ICON.png (сессия 8, доп. 59)
- Из `logo-drafts/LOGO ICON.png` (1024×1024, макет на бетонном фоне) вырезана тёмная плитка по порогу яркости (bbox 129..901, 128..900; тень обрезана — кроп 137..893, 136..892), квадрат скруглён (радиус ≈ 160/756 стороны, суперсэмплинг ×4) и сжат: `assets/icon.png` 512×512 RGBA (≈304 КБ), `assets/icon-256.png` 256×256, `assets/icon.ico` мультиразмерный (16–256, ≈124 КБ). Палитровый вариант 256 цветов отбракован (полосы на тёмном фоне). Иконка в `.exe` будет встроена на этапе release-сборки.

## 28.12.2026 — MCP: полный цикл проверен end-to-end (сессия 8, доп. 58)
- Через `yadirust-mcp` (stdio): `yd_get_status` (подключение RU/Москва/Ростелеком), `yd_get_account` (подключён), `yd_list_tools` — 16 инструментов (включая `yd_skip_files`); `yd_add_upload` тестового файла в `/Yadirust-test` → `completed`; `yd publish` (CLI) → ссылка `https://yadi.sk/i/…`; `yd_add_download` по этой ссылке в scratch → `completed`; `yd_verify_task` → `completed`; `yd_remove_task` для обеих задач; `yd unpublish` → «Публичный доступ закрыт». Тестовые задачи удалены; на Диске в `/Yadirust-test` остались тестовые папка/файлы (удалить вручную в вебе при желании).

## 28.12.2026 — фикс дерева файлов: сворачивание папок и отступ строк (сессия 8, доп. 57)
- Сворачивание не работало: ключ `collapsed_dirs` при клике по стрелке формировался как `task-folder`, а `build_file_rows` искал `task|folder` — исправлен формат ключа (`|`).
- Отступ: у строк папок и файлов отступ теперь на всём ряду (`pl(12 + 22*depth)`, `pr(12)`), как `indent1` на макете (раньше сдвигался только текст внутри ячейки пути). GUI пересобран (PID 61228).

## 28.12.2026 — один счётчик файлов (вариант A), дерево папок со сворачиванием, без «Ничего»/«Инвертировать» (сессия 8, доп. 56)
- Счётчик файлов: убрана строка «Файлов: X из Y» под полосой (там только % и байты); панель «Скачивать: N из M файлов · объём» показывается только при наличии пропущенных, с единственной кнопкой «Все» (кнопки «Ничего» и «Инвертировать» удалены); заголовок «ФАЙЛЫ» без числа; карточка статистики — «N из M / файлов скачано».
- Список файлов: дерево папок — `build_file_rows` (группировка по каталогам относительно корня), папки — сворачиваемые (▾/▸, `Root.collapsed_dirs` по ключу `task_id|путь`), у папки галка tri-state (✓ / − / пусто), размер, прогресс, статус, ПКМ «Не скачивать папку» / «Скачать папку»; файлы внутри с отступом и именем файла; у выгрузки — плоско как раньше. GUI пересобран (PID 54144).

## 28.12.2026 — фикс: галка «не скачивать» не снималась (инвертированный флаг) (сессия 8, доп. 55)
- В GUI клик по галке и пункт ПКМ передавали `skipped = !checked` наоборот (для отмеченного файла слали `skipped=false` — no-op). Исправлено: цель = `!skipped_file`; подпись ПКМ-пункта — «Скачать» для пропущенного, «Не скачивать» для скачиваемого. Движок/API были верны (живая проверка ранее). GUI пересобран (PID 58024).

## 28.12.2026 — выбор файлов для скачивания (вариант C): галки, ПКМ-меню, «Все/Ничего/Инвертировать» (сессия 8, доп. 54)
- Движок: `Engine::set_files_skipped(task_id, indices, skipped)` — `Skipped` («не скачивать») / обратно `Pending`; уже `Done` не трогаются; у активной задачи пропуск разрешён (воркер бросает файл, `.part` удаляется, байты вычитаются из счётчиков), возврат в очередь во время активности — ошибка «поставьте на паузу»; `start_download` сохраняет `Skipped` и считает итоги без пропущенных; очередь и `not_done` не берут `Skipped`; `FileOutcome::Skipped`/`StreamEnd::Skipped` в `download.rs`. Файлы без рантайма (пауза/завершена/ошибка) правятся в Store с пересчётом итогов.
- Сервис/API: `AppService::set_files_skipped`, `POST /api/v1/tasks/{id}/files/skip` `{indices, skipped}`, `ControlClient::set_files_skipped`; CLI `yd skip/unskip <id> <idx…>`; MCP `yd_skip_files` (16 инструментов); пример в `docs/mcp-examples.md`.
- GUI (вариант C): над таблицей файлов у задач скачивания — «Скачивать: N из M файлов · объём» и кнопки «Все» / «Ничего» / «Инвертировать»; в строках галка (у скачанных заблокирована), пропущенные серые, статус «пропущен»; ПКМ по файлу — «Не скачивать» / «Скачать». Если у завершённой задачи вернули файлы — появляется кнопка «Докачать» (и в ПКМ-меню задачи).
- Тест движка `skip_file_then_enable_back_after_completion` (зелёный); живьём на паузной задаче: skip уменьшил объём ровно на размер файла, статус `skipped`, unskip вернул объём и `pending`. GUI пересобран (PID 60092).

## 28.12.2026 — публичные ссылки сохраняются между перезапусками (сессия 8, доп. 53)
- `yd-core::Store`: таблица `public_links` (task_id → JSON), методы `set/get/list/delete_public_links`. `AppService::publish_task` сохраняет ссылки после публикации, `unpublish_task` и `remove` удаляют; новые `stored_public_links(id)` и `stored_public_links_all()`. Контрольный API: `GET /api/v1/tasks/{id}/publish` возвращает сохранённые ссылки (`ControlClient::stored_links`). GUI при старте подгружает все сохранённые ссылки в `public_links` — после перезапуска у задачи сразу видны «Открыть ссылку»/«Снять с публикации» и строка ссылки. Проверено живьём: `yd publish` задачи SCREENS → ссылка, перезапуск GUI → `GET …/publish` вернул 200 с той же ссылкой. Тесты yd-core/yd-service зелёные; GUI пересобран (PID 37208 → перезапуск после проверки).

## 28.12.2026 — ПКМ-меню: «Открыть папку» и «Открыть ссылку»; в «Настройках» убрано дублирование пути (сессия 8, доп. 52)
- В контекстном меню задачи в списке: у скачанных (неактивная задача) — «Открыть папку» справа от «Продолжить»; у завершённой выгрузки после «Получить ссылку» — «Открыть папку» и (если опубликована) «Открыть ссылку». Захваты `m_dir` (`t.dest_dir`) и `m_pub_url`.
- В «Настройках» убрана строка «Сейчас: <путь>» под полем «Папка скачивания по умолчанию» (путь уже в поле). GUI пересобран (PID 10016).

## 28.12.2026 — кнопки «Открыть папку» и «Открыть ссылку»; путь в детали — просто текст (сессия 8, доп. 51)
- Путь «Папка: …» в детали больше не кликабельный. В ряду действий: у скачанных (неактивная задача) — «Открыть папку» сразу справа от «Продолжить» (перед «Проверить хэши»); у завершённой выгрузки — «Получить ссылку» → «Открыть папку» → «Открыть ссылку» (если опубликована, открывает публичный URL в браузере) → «Снять с публикации» (если опубликована) → «Удалить». `render_actions` принимает `open_dir: PathBuf` и `pub_url: Option<String>` (вместо `has_pub_links`). GUI пересобран (PID 40216).

## 28.12.2026 — кнопка «Куда сохранить…» с подсказкой; подсказки на пути и «×» (сессия 8, доп. 50)
- В шапке кнопка «Выбрать папку…» переименована в «Куда сохранить…», добавлен tooltip: «Папка, куда скачается следующая ссылка. По умолчанию — папка из настроек. Сбросить выбор — крестик рядом с путём.»; подсказки также у «×» (сброс) и у пути в шапке (полный путь при наведении). `Button::tooltip` принимает строку; для `div` — `.tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(text).build(window, cx))`. GUI пересобран (PID 29252).

## 28.12.2026 — путь выбранной папки в шапке — с обрезкой начала (виден конец) (сессия 8, доп. 49)
- `ellipsize_start(s, 30)` в `yd-app`; в шапке при выбранной папке для текущей загрузки показывается «→ …\конец\пути\папка» вместо обрезки конца (`truncate`). Переименование кнопки «Выбрать папку…» — ждём выбор автора из предложенных вариантов. GUI пересобран (PID 60140).

## 28.12.2026 — вход по коду заработал вживую; копирование кода и показ способа подключения (сессия 8, доп. 48)
- Автор подключился к аккаунту вариантом 1 (вход по коду) — device flow работает с реальным OAuth-приложением.
- Код входа в GUI теперь кликабельный: клик по коду — в буфер обмена + запись в журнал «Скопировано в буфер: код …», ПКМ → «Скопировать код»; под кодом подсказка «Клик по коду или ПКМ — скопировать».
- Способ подключения запоминается: `AppSettings.account_auth_method` (`"code"` / `"token"`, очищается при выходе); `AppService::set_token_with_method` (device flow → `"code"`, ручной ввод → `"token"`), `set_token` остался обёрткой; в секции «Аккаунт» у подключённого аккаунта выводится «… · подключено по коду» / «… · подключено токеном вручную». Тесты yd-core/yd-service зелёные; GUI пересобран (PID 57472). Для уже подключённого до фикса аккаунта способ появится после переподключения.

## 28.12.2026 — очистка чувствительных данных из репозитория и переписывание истории git (сессия 8, доп. 47)
- Из всех 88 коммитов (fast-export → правка данных → fast-import) и рабочего дерева вычищены: реальные IP-адреса автора (заменены на документационные 203.0.113.10, 198.51.100.7, 203.0.113.11), имя пользователя Windows в путях (→ User), город/регион (→ Москва/Московская область), имя автора (→ «Автор» и словоформы), реальные публичные ссылки Яндекс.Диска и Облака Mail.ru (→ примеры), имя файла и название задачи из журнала (→ нейтральные). Ветка backup/pre-split удалена, старые объекты вычищены (`reflog expire` + `gc --prune=now`); проверено: в истории и дереве 0 совпадений, `cargo test -p yd-api` зелёный.
- В `.gitignore` добавлены `control.json`, `logs/`, `state.db`, `state.db-*` (данные запущенной программы).
## 28.12.2026 — проверка MCP по stdio (сессия 8, доп. 46)
- `yadirust-mcp` (stdio, `--control-file`): `initialize` + `tools/list` — 15 инструментов; `yd_get_status` (версия, PID, 0 активных, подключение RU/Москва/Ростелеком), `yd_get_account` (сейчас не подключён), `yd_get_settings`, `yd_list_tasks` (видит completed SCREENS и paused «новогодний архив»), `yd_get_task` (completed, 14 файлов); ошибки корректные: `yd_add_download` с левой ссылкой → 400 «ссылка не распознана», `yd_get_task` с неизвестным id → 404 «не найдено», `yd_list_remote` без токена → 400 `no_token`, `yd_get_connection` один раз 502 (временный 504 от сервиса Яндекса). Полный цикл `yd_add_upload` → publish → `yd_add_download` → `yd_verify_task` → `yd_remove_task` не прогнан: аккаунт отключён (Автор вышел для проверки входа по коду); повторить после подключения аккаунта.

## 28.12.2026 — `docs/mcp-examples.md`: 12 сценариев применения MCP для пользователя (сессия 8, доп. 45)
- Написан `docs/mcp-examples.md`: реальные кейсы (скачать по ссылке в папку, пачка ссылок, что качается/ETA, пауза/продолжить, выгрузка, публичная ссылка, проверка хэшей, место на Диске, просмотр своего Диска, перенос из Облака Mail.ru, проверка связи, чистка задач) с именами инструментов и примерами реплик; ограничения (нужен запущенный GUI; publish/unpublish и удаление на Диске в MCP пока нет). В TASKS.md добавлен пункт перепроверить примеры после подключения MCP.

## 28.12.2026 — «Настройки»: кнопки помощи над вариантами, секция «Аккаунт» карточкой, убран текст возле хэша (сессия 8, доп. 44)
- Кнопки «Как подключить аккаунт?» и «Возможности без подключения» перенесены в начало секции «Аккаунт Яндекс.Диска» (над «Вариант 1»/«Вариант 2»); заголовок секции крупнее (text_sm, полужирный), вся секция — карточка с фоном, рамкой и скруглением (и в подключённом, и в неподключённом состоянии).
- У чекбокса «Проверять хэши при скачивании» убран текст «наведите — зачем можно выключить» (всплывающая подсказка при наведении осталась). GUI пересобран (PID 44112).

## 28.12.2026 — «Настройки → Аккаунт»: поля сгруппированы по вариантам (сессия 8, доп. 43)
- Раньше поля ClientID/secret для входа по коду были в отдельной секции внизу, а поле токена — выше: визуально путаница. Теперь в блоке «Аккаунт»: «Вариант 1 — вход по коду (рекомендуется)» → поля ClientID + Client secret + «Сохранить» → кнопка «Подключить по коду»/код → «Вариант 2 — токен вручную (запасной)» → поле токена + «Сохранить токен». Отдельная секция «Приложение OAuth» убрана. GUI пересобран (PID 63332).

## 28.12.2026 — кнопка «Возможности без подключения» (сессия 8, доп. 42)
- В секции «Аккаунт» рядом с «Как подключить аккаунт?» — кнопка «Возможности без подключения» → модальное окно `render_offline_help`: что работает без аккаунта (скачивание по публичным ссылкам Яндекс.Диска и Облака Mail.ru, докачка/пауза/многопоточность, проверка хэшей, папка сохранения, журнал) и что требует аккаунта (выгрузка, папки на Диске, публичная ссылка). Поле `offline_help_open`. GUI пересобран (PID 54864).

## 28.12.2026 — «Как подключить аккаунт?»: отдельное окно с 4 сворачиваемыми секциями (сессия 8, доп. 41)
- Инлайн-инструкция из «Настроек» убрана; кнопка «Как подключить аккаунт?» открывает модальное окно `render_help_modal`: секции 1 «Подключение — создание приложения», 2 «Вариант 1 — вход по коду (рекомендуется)», 3 «Вариант 2 — токен вручную (запасной)», 4 «Безопасность и риски способов» (сравнение: одинаковые права/хранение токена; код безопаснее — токен не проходит через адресную строку/буфер/скриншоты, код одноразовый; минус — Client secret в настройках без шифрования; если токен утёк — доступ до отзыва). Состояние раскрытия `help_sec: [bool;4]` (по умолчанию 1 и 2 открыты), тело прокручивается (`overflow_y_scroll`, max_h 520), закрытие по «Закрыть»/клику по фону, при успешном входе по коду закрывается само. GUI пересобран (PID 44396).

## 28.12.2026 — GUI: кнопка «Подключить по коду» (device flow) и инструкция в два варианта (сессия 8, доп. 40)
- Секция «Аккаунт» (не подключено): кнопка «Подключить по коду» → `device_start`, опрос `device_state` раз в секунду, показ кода (крупно), ссылка `oauth.yandex.ru/device` (клик — открыть, ПКМ — копировать), сообщение/ошибка; при `done` — `request_account`, журнал, инструкция сворачивается. Поля: `device_state/device_polling/device_last_poll/device_start_slot/device_status_slot`.
- Инструкция «Как подключить аккаунт?»: общая часть (создание приложения) + «Вариант 1 — вход по коду (рекомендуется)» + «Вариант 2 — токен вручную (запасной)». Кнопка переименована, низ секции обновлён.
- Проверено: без ClientID `POST /api/v1/account/device` → ошибка «не задан ClientID приложения Яндекс OAuth…» (в журнал). GUI пересобран (PID 53824).

## 28.12.2026 — «Настройки»: поля ClientID / Client secret приложения OAuth (сессия 8, доп. 39)
- В окне «Настройки» под секцией «Аккаунт Яндекс.Диска» — секция «Приложение OAuth (для входа по коду)»: поля `ClientID` и `Client secret` (секрет маскированный, показывается всегда) + кнопка «Сохранить» (`on_save_oauth_app` → `update_settings` `oauth_client_id`/`oauth_client_secret`, пустое поле очищает; результат в журнал). Значения подгружаются из настроек при старте. GUI пересобран (PID 55992). Проверено: `PATCH /api/v1/settings` round-trip новых полей и очистка.

## 28.12.2026 — контекстное меню по ПКМ на задаче в списке (сессия 8, доп. 38)
- На карточке задачи в левой панели — `.context_menu`: «Пауза» (активные), «Продолжить» (`Paused`/`Failed`), «Проверить хэши» (неактивная, не выгрузка, есть готовые файлы — проверяется по `task_detail`), у завершённой выгрузки «Получить ссылку» и «Снять с публикации» (если опубликована), «Удалить» (модалка подтверждения). Все действия работают без выбора задачи/перехода в деталь. GUI пересобран (PID 11340).

## 28.12.2026 — кнопки «Получить ссылку / Снять с публикации / Удалить» в одном ряду (сессия 8, доп. 37)
- `render_actions` получил `is_upload` и `has_pub_links`: для завершённой задачи выгрузки в ряд действий перед «Удалить» добавляются «Получить ссылку» и (если опубликована) «Снять с публикации»; отдельный ряд кнопок убран — остался только блок со ссылками/подсказкой. GUI пересобран (PID 62120).

## 28.12.2026 — фикс: «+ Новая папка…» в окне выгрузки реально создаёт папку на Диске (сессия 8, доп. 36)
- Раньше папка только подставлялась в путь и создавалась при выгрузке — поэтому переход по хлебным крошкам в новую папку давал ошибку (404), а в списке её не было. Теперь: `AppService::create_remote_folder` (`PUT /api/v1/remote` `{path}` → `create_folder`, 409 — ок), `ControlClient::create_remote_folder`; GUI: `create_upload_folder` создаёт папку в фоне (`upload_mkdir_slot`), после успеха заходит в неё и грузит список, пишет в журнал «Папка создана на Диске: …»; ошибка — в журнал. Подсказка в окне: «папка создаётся на Диске сразу».
- Живая проверка: `PUT /api/v1/remote {"path":"/Yadirust-test/папка_проверка"}` → 200; листинг новой папки → 200 (пустая, не 404). Тест `control_api` дополнен `create_remote_folder`. GUI пересобран (PID 40372).

## 28.12.2026 — вход по коду (device flow): API, сервис, CLI (сессия 8, доп. 35)
- `yd-api::oauth`: `OAuthClient::request_device_code` (`POST /device/code` → `DeviceCode {device_code,user_code,verification_url,interval,expires_in}`), `poll_token` (`POST /token`, `grant_type=device_code`, `Authorization`/`client_secret` — если задан; `authorization_pending` → `TokenPoll::Pending`); wiremock-тест `device_flow_request_and_poll`; в workspace добавлена фича reqwest `form`.
- Настройки: `oauth_client_id`, `oauth_client_secret`, `oauth_device_id` (AppSettings + SettingsPatch; пустая строка очищает). `AppService::device_start`/`device_state`: запрос кодов, фоновая проверка каждые `interval` сек (до `expires_in`), при токене — `set_token` (диспетчер учётных данных Windows) и состояние `done`; `POST/GET /api/v1/account/device`; `ControlClient::device_start/device_status`.
- CLI: `yd login` без аргумента — вход по коду (печатает ссылку и код, ждёт подтверждения); `yd login <токен>` — как раньше; `yd settings --oauth-client-id <id> [--oauth-client-secret <секрет>]`.
- Осталось: GUI-блок в «Настройках» (по макету) и живая проверка с ClientID/секретом приложения автора `OAuth-приложение`.

## 28.12.2026 — этап 10: публичная ссылка в GUI + живая проверка (сессия 8, доп. 34)
- GUI (деталь завершённой задачи выгрузки): кнопка «Получить ссылку» → `AppService::publish_task` в фоне (`publish_slot`), ссылка копируется в буфер, пишется в журнал, показывается строкой (клик — открыть в браузере, ПКМ — скопировать); кнопка «Снять с публикации» (`unpublish_slot`) → «Публичный доступ закрыт». Пока задачи нет ссылок — подсказка.
- Живая проверка: `yd upload publ_probe.txt --dest /Yadirust-test` → «готово» → `yd publish` → `/Yadirust-test/publ_probe.txt	https://yadi.sk/i/ZzYyXxWwVvUuTt` → `yd unpublish` → «Публичный доступ закрыт»; после снятия `cloud-api …/public/resources?public_key=…` → 404 (доступ закрыт). Тестовая задача удалена; публикация временная (снята). GUI пересобран (PID 59436).

## 28.12.2026 — этап 10: публичная ссылка — CLI (сессия 8, доп. 34)
- `yd publish <task_id>` — печатает `путь<TAB>ссылка` для каждого опубликованного корня задачи выгрузки; `yd unpublish <task_id>` — закрывает публичный доступ.

## 28.12.2026 — этап 10: публичная ссылка — сервис и контрольный API (сессия 8, доп. 34)
- DTO `PublicLink {path,url,public_key}`, `PublishResponse {links}`; `AppService::publish_path/unpublish_path/publish_task/unpublish_task` (пути задачи выгрузки = `join_remote(dest_dir, имя локального корня)`); `POST/DELETE /api/v1/tasks/{id}/publish`; `ControlError`/`ApiErr`: `CoreError::Api` → 502 `api_error`; `ControlClient::publish_task/unpublish_task`.
- Тест `control_api::upload_file_via_control_api` расширен: после выгрузки `publish_task` → ссылка `https://yadi.sk/d/…` на `/backups/upl.txt`, `unpublish_task` → Ok. Тесты зелёные.

## 28.12.2026 — этап 10: публичная ссылка — API публикации (сессия 8, доп. 34)
- `yd-api`: `publish(path)` (`PUT /v1/disk/resources/publish` → `Link`), `unpublish(path)` (`PUT /v1/disk/resources/unpublish`), `resource_public(path)` (`GET /v1/disk/resources?path=&fields=public_key,public_url` → `(public_url, public_key)`); wiremock-тест `publish_unpublish_and_public_fields`. `yd-core`: `CoreError::Api(String)` для ошибок API в сервисе.

## 28.12.2026 — TASKS: закрыты пункты GUI/выгрузки (сессия 8, доп. 33)
- TASKS.md: [x] «Форма новой загрузки + список задач + прогресс», [x] «Управление», [x] «Загрузка файла и папки на свой диск» (живая проверка + GUI-форма C); имена бинарей в пункте release поправлены на `yadirust.exe`/`yadirust-mcp.exe`/`yd.exe`. Открытыми остаются: «Публичная ссылка после выгрузки» (`publish`/`unpublish`), Device flow, end-to-end MCP через Hermes, release-сборка.

## 28.12.2026 — поле перетаскивания выше в 2 раза; единый термин «Выгрузить/Выгрузка» (сессия 8, доп. 33)
- Зона «Перетащите файлы или папки сюда» в левой панели: высота `h(px(116.))` (было ~56 px), содержимое по центру (`justify_center()`).
- Единый термин для отправки на Диск: кнопка в шапке «Выгрузить на Диск…» (была «Загрузить на Диск…»), кнопка в окне «Выгрузить» (была «Загрузить»), подсказка в журнале «…нажмите „Выгрузить“»; заголовок окна «Выгрузка на Диск» и карточка «выгружено» — уже были. GUI пересобран (PID 55220).

## 28.12.2026 — список задач: стрелки ↓/↑ (вариант A), объёмы всегда в ГБ, скорость справа; зона drop влево; увеличиваемый список папок (сессия 8, доп. 32)
- Пометка типа задачи (вариант A): плашка 22×22 со скруглением 7 слева от названия — **↓ скачивание — зелёная** (`pal.ok`, фон `ok.opacity(0.16)`), **↑ выгрузка — цвет акцента** (`pal.accent`, фон `accent.opacity(0.14)`); залитые SVG `ICON_DOWN_SVG`/`ICON_UP_SVG` (как `ICON_PAUSE_SVG`). Цвета исправлены по просьбе автора (в макете было наоборот — `sketches/task-arrows.html` тоже поправлен).
- Мета-строка карточки задачи: объёмы всегда в ГБ (`fmt_gb`: ≥1 ГБ — один знак, меньше — два), справа у активных задач — скорость в Мбит/с (сглаживание `list_spec: HashMap<id,(bytes,Instant,bps)>`, `update_list_speeds` в refresh).
- Зона «Перетащите файлы или папки сюда» перенесена из детали в левую панель — в самый низ, над полоской журнала (id `drop-hint` в `render_master`; из `render_detail` убрана).
- Список папок на Диске: кнопка «Развернуть список ▾ / Свернуть список ▴» (`upload_folders_big`), высота списка 180 ↔ 420 px; окно выгрузки ограничено 94% высоты окна и прокручивается.
- GUI пересобран (PID 9104). Визуально проверяет Автор.

## 28.12.2026 — макет: пометки задач стрелками ↓/↑ + зона перетаскивания в левой панели (сессия 8, доп. 31)
- `sketches/task-arrows.html`: три варианта пометки типа задачи стрелками — **A** плашка 22×22 со стрелкой слева от названия (↓ — акцент, ↑ — зелёный; рекомендую), **B** тонкая стрелка без фона перед названием, **C** стрелка справа перед процентом («↓ 14%»). Светлая и тёмная темы, 4 задачи (пауза/выгружается/готово/качается), внизу левой панели — зона «Перетащите файлы или папки сюда» (перенос из детали, п. 1) над полоской журнала. Проверено в браузере.

## 28.12.2026 — GUI: форма выгрузки на Диск (вариант C) и перетаскивание файлов в окно (сессия 8, доп. 30)
- Шапка: кнопка «Загрузить на Диск…» (открывает окно выгрузки). Деталь: пунктирная зона «Перетащите файлы или папки сюда» (клик — открыть окно).
- Окно «Выгрузка на Диск» (`render_upload`): «Что выгрузить» — «Выбрать файлы…» (`rfd pick_files`) / «Выбрать папку…» (`pick_folder`), чипы путей с «✕»; «Папка на Диске» — браузер папок твоего Диска: хлебные крошки, «.. наверх», список подпапок (через `AppService::list_remote`, фоновый слот `upload_remote_slot`), «+ Новая папка…» (инлайн-поле; папка создаётся на Диске при выгрузке), «Выбрать эту папку»; чекбокс «Перезаписывать существующие файлы на Диске» (дефолт из `settings.overwrite_uploads`); превью «Будет выгружено: … → /путь»; «Отмена / Загрузить» (`AppService::create_upload`). Ошибки — в журнал.
- Перетаскивание из проводника: на корневом div — `.on_drop(|paths: &ExternalPaths, …)` (gpui-fast-windows шлёт `FileDropEvent` → активный drag `ExternalPaths` → MouseUp → drop); пути сразу попадают в окно выгрузки, в журнал — подсказка.
- Живая проверка: `yd upload` папки `yd_probe` с подпапкой → «готово» 2/2 файла (14 Б), на Диске видны `a.txt` и `sub/b.txt`; тестовая задача удалена. GUI пересобран (PID 32064). Визуально форму проверяет Автор.

## 28.12.2026 — макет C доработан: перетаскивание без кнопки + выбор папки на Диске (сессия 8, доп. 29)
- Вариант C (`sketches/upload.html`): убрана непонятная кнопка «Перетащить на Диск» из шапки. Вместо неё: файлы/папки перетаскиваются из проводника в любое место окна → оверлей «Отпустите, чтобы выгрузить на Диск» → открывается окно «Выгрузка на Диск» с уже добавленными путями; в шапке — обычная кнопка «Загрузить на Диск…» (запасной вход: «Выбрать файлы…» / «Выбрать папку…»), в детали — постоянная зона «Перетащите файлы или папки сюда» (клик = демо).
- Выбор папки на Диске (вариант C): поле «Папка на Диске» → браузер папок: хлебные крошки, «.. наверх», список подпапок (из дерева Диска), «+ Новая папка…» (инлайн-поле), «Выбрать эту папку»; выбранная папка подставляется в превью «Будет выгружено: … → путь». Вкладки A и B не менялись. Проверено в браузере (1400×1000): светлая/тёмная темы, навигация, создание папки, выбор, оверлей.

## 28.12.2026 — живая проверка выгрузки на реальный Диск + свои статусы для выгрузки (сессия 8, доп. 28)
- Автор подключил токен (аккаунт автор, 2.5 ТБ из 4.0 ТБ). Живая выгрузка: `yd upload yadirust_test.txt --dest /Yadirust-test` → задача → `[готово]`, файл виден на Диске (`yd remote /Yadirust-test`: `yadirust_test.txt` 42 Б). Тестовая задача удалена из списка; тестовый файл 42 Б остался на Диске в `/Yadirust-test/` (удаляется в веб-интерфейсе; API удаления пока нет).
- Статусы для выгрузки: GUI `task_status_text(status, upload)` и CLI `human_status(status, upload)` — у `Upload` теперь «обход папок» и «выгружается» вместо «обход ссылки»/«качается». GUI/CLI пересобраны, GUI PID 18068.

## 28.12.2026 — инструкция: права Диска в новом консоли OAuth (cloud_api:disk.*) (сессия 8, доп. 27)
- В новом интерфейсе oauth.yandex.ru/client/new нет готового «Доступ к Диску»: на шаге «Права доступа к данным пользователей» в разделе «Дополнительные» в поле «Название доступа» вводятся технические права и выбираются из выпадающего списка. Инструкция исправлена: `cloud_api:disk.read` (чтение всего Диска), `cloud_api:disk.write` (запись в любом месте Диска), `cloud_api:disk.info` (доступ к информации о Диске) — каждая копируется кликом/ПКМ; «Основные» права не нужны; далее «Продолжить» → «Все верно, создать приложение».
- `copy_link` пишет в журнал «Скопировано в буфер: …» (раньше текст был только про ClientID). GUI пересобран (PID 57780).

## 28.12.2026 — инструкция по токену: ссылка Redirect URI копируется, Suggest Hostname — пустым (сессия 8, доп. 26)
- Шаг 2 разбит на части: `https://oauth.yandex.ru/verification_code` в строке «В «Redirect URI» укажите:» — ссылка-ссылка `copy_link("help-link-redirect", …)` (клик или ПКМ → «Скопировать ссылку»); добавлено «поле Suggest Hostname (хост страницы с кнопкой или виджетом авторизации) можно не заполнять — оставьте пустым», отмечено «отметьте платформу „Веб-сервисы“».
- GUI пересобран (PID 37416); `cargo check -p yd-app` чисто.

## 28.12.2026 — инструкция по токену: тип приложения, верификация Госуслуг, копирование ссылок ПКМ (сессия 8, доп. 25)
- «Как получить токен?»: в шаге 2 — выбрать «Для авторизации пользователей», окно «Пройдите верификацию» (Госуслуги) можно закрыть (не обязательна; без неё на странице разрешения пометка «Сервис не верифицирован», токен выдаётся; верификация нужна лишь для снятия пометки, Яндекс Пэй и большего числа приложений).
- Все ссылки в инструкции: ПКМ → «Скопировать ссылку» (`cx.write_to_clipboard(ClipboardItem::new_string)`), клик — открыть (подчёркивание при наведении). Шаблонная ссылка `oauth.yandex.ru/authorize?response_type=token&client_id=ВАШ_CLIENT_ID` сделана ссылкой: клик/ПКМ — копирует шаблон и пишет в журнал «подставьте свой ClientID».
- `cargo check -p yd-app` чисто.

## 28.12.2026 — макет выгрузки на Диск: три варианта входа (сессия 8, доп. 25)
- `sketches/upload.html`: один файл, вкладки A/B/C + переключатель светлой/тёмной темы. **A** — тумблер «Скачать / На Диск» в шапке; **B (рекомендую)** — кнопка «Загрузить на Диск…» рядом со «Скачать» → окно в стиле «Настроек»: «Выбрать файлы…» / «Выбрать папку…», чипы выбранных путей, поле «Папка на Диске» (по умолчанию `/`), чекбокс «Перезаписывать существующие файлы», подсказка про токен, «Отмена / Загрузить»; **C** — «перетащить файлы/папки в окно» (зависит от поддержки drop-файлов в GPUI — проверить). В контексте: список задач с задачей выгрузки «ролик_финал», деталь («На Диск: /backups/2026», «выгружено», путь на Диске, статус «выгружается»), журнал. Проверено в браузере (1400×1000): все вкладки, тёмная тема, модалка, полосы прогресса.

## 28.12.2026 — TASKS: этап 10 (выгрузка на Диск) отмечен в бэкенде (сессия 8, доп. 24)
- TASKS.md: «Загрузка файла и папки на свой диск» → `[~]` (движок, API, CLI, MCP готовы, тесты на mock зелёные; осталась живая проверка с токеном и GUI-форма выгрузки по макету); MCP-строка обновлена. «Публичная ссылка после выгрузки» (`publish`/`unpublish`) — следующий пункт этапа 10.

## 28.12.2026 — GUI: задачи выгрузки на Диск (сессия 8, доп. 24)
- Деталь задачи выгрузки: под заголовком вместо ссылки — «На Диск: /папка», карточка «выгружено» вместо «скачано», в таблице файлов путь — `remote_path` (путь на Диске), скорость показывается и у `Uploading`, кнопка «Проверить хэши» для выгрузки скрыта (`has_done` только не для `TaskKind::Upload`). «Папка:» — локальный корень (открывается в проводнике).

## 28.12.2026 — этап 10: MCP-инструмент `yd_add_upload` включён (сессия 8, доп. 24)
- Описание `yd_add_upload` обновлено (выгрузка работает, нужен OAuth-токен); инструмент уже ходит в `POST /api/v1/uploads` через `ControlClient::add_upload`.

## 28.12.2026 — этап 10: `yd upload` в CLI (сессия 8, доп. 24)
- `yd upload <пути>... --dest <папка на Диске> [--overwrite]` (по умолчанию `--dest /`): относительные пути превращаются в абсолютные, запрос `POST /api/v1/uploads`, печатается id задачи.

## 28.12.2026 — этап 10: выгрузка через контрольный API и сервис (сессия 8, доп. 24)
- `AppService::create_upload` (требует токен; `overwrite` из запроса или настройки `overwrite_uploads`; `concurrency` из запроса или настроек) → `Engine::create_upload_task` + `Command::StartUpload`; `POST /api/v1/uploads` вместо заглушки 501 → 202 `{task_id}`.
- Тест `control_api::upload_file_via_control_api`: без токена 400 «не подключён», с токеном выгрузка → `Completed`, файл `/backups/upl.txt` `Done` 8 байт; ожидание 501 в старом тесте заменено на 400. `yd-service` 3 + 4 теста зелёные.

## 28.12.2026 — этап 10: движок выгрузки на свой Диск (сессия 8, доп. 24)
- `yd-engine/src/upload.rs`: обход локальных путей `scan_local` (папки рекурсивно, пустые папки тоже, сортировка по имени), `worker_loop` + `upload_one`: на файл свежий `upload_href(path, overwrite)` → `PUT` потоком (чанки 256 КБ) с прогрессом по байтам; папка назначения создаётся `create_folder` (409 — ок); ретраи 429/5xx/сеть/протухшая ссылка (свежий href); `overwrite=false` и файл уже есть (409) → файл `Skipped`; при ретрае счётчики файла сбрасываются (PUT с нуля).
- `Engine`: `create_upload_task(paths, dest_dir на Диске, options)` (абсолютные пути, `title` = имя первого пути, `dest_dir` задачи = общий локальный родитель), `start_upload`, `Command::StartUpload` (проверка токена: без токена — `InvalidInput` «аккаунт… не подключён»), `Resume`/`StartDownload` → `start_dispatch` по виду задачи; `upload_coordinator` (обход → создание папок → пул воркеров → тикер/чекпоинты → итог `Completed`, если все `Done`/`Skipped`, иначе `Failed`); verify-only для задачи выгрузки запрещён (`InvalidInput`).
- Тесты `tests/upload.rs` на axum-mock (5): папка+файл рекурсивно с пустой папкой и содержимым, `overwrite=false` → `Skipped` / `overwrite=true` → замена, ретраи 503 (href и PUT) + свежий href, пауза/продолжение, отказ без токена. Всего `yd-core` 10, `yd-engine` 8+13+5+5 — зелёные.

## 28.12.2026 — этап 10: API Диска — upload_put потоком (сессия 8, доп. 24)
- `DiskClient::upload_put(href, size, body)` — `PUT` тела по upload-ссылке с `Content-Length`; 2xx — успех, иначе `ApiError::Api` (`error_from_body`). Юнит-тест wiremock: тело + Content-Length, 201 → Ok, 409 → `DiskPathExistsError`.

## 28.12.2026 — этап 10: модель выгрузки (папка назначения на Диске) (сессия 8, доп. 24)
- `TaskSource::LocalPaths { paths, dest_dir }` — добавлено поле `dest_dir`: папка на своём Диске, куда выгружаем (`/` или `/backups`).

## 28.12.2026 — залитые иконки кнопки пауза/продолжить (сессия 8, доп. 23)
- `IconName::Pause/Play` из набора Lucide рисуются контуром (полые фигуры) — заменены на собственные залитые SVG (`ICON_PAUSE_SVG` / `ICON_PLAY_SVG`, `fill="currentColor"`), `Icon::default().data(...).with_size(px(15.)).text_color(icon_fg)`; цвет по-прежнему задаётся `text_color` в обеих темах.
- `cargo check -p yd-app` чисто. GUI не перезапускался: идёт загрузка задачи … (активная), перезапуск — по готовности/разрешению.

## 28.12.2026 — «Продолжить» для задач с ошибкой; «Проверить хэши» только когда есть готовые файлы (сессия 8, доп. 22)
- `render_actions` получил `has_done` (есть файлы `Done`): кнопка «Проверить хэши» показывается только у неактивных задач с готовыми файлами; «Продолжить» — для статусов `Paused` и `Failed` (после ошибки/проверки можно докачать).
- `docs/ui-kit.md`: рецепт действий задачи обновлён. Сборка чистая.

## 28.12.2026 — verify-only проверяет только скачанные файлы, недокачанные не ломает (сессия 8, доп. 22)
- `Engine::start_verify`: в проверку попадают только файлы, скачанные целиком — `Done` и `Failed` без `.part` (перепроверка после замены файла); недокачанные (с `.part`, `Pending`/пауза) пропускаются. Если проверять нечего — `InvalidInput` «нет готовых файлов для проверки».
- `verify_coordinator`: очередь и подсчёт результата только по проверяемым файлам (`total_files` = число проверяемых); если все проверяемые совпали, но задача не была завершена (есть недокачанные) — итог `Paused` (не «ошибка»), докачка доступна; если все файлы были готовы — `Completed`; при несовпадении/отсутствии среди проверяемых — `Failed` с прежним текстом.
- Тесты `yd-engine`: 8 + 13 + 5 зелёные (включая `verify_only_detects_mismatch_and_missing`).

## 28.12.2026 — кнопка пауза/продолжить в списке задач (вариант B), без текстовых статусов (сессия 8, доп. 21)
- В карточке задачи слева — круглая кнопка 30×30 справа по центру: `IconName::Pause`/`IconName::Play` (gpui_kit::component::{Icon, IconName, Sizable}); светлая тема — белая с рамкой, hover с акцентной рамкой; тёмная — жёлтая заливка `pal.accent` с тёмной иконкой, hover `accent.opacity(0.85)`. Показывается для Queued/Scanning/Running/Verifying (⏸) и Paused (▶); `cx.stop_propagation()`, действие через `act("Пауза: …" / "Продолжено: …")`.
- Текстовые статусы «качается» и «пауза» в строке задачи убраны (состояние видно по иконке, полосе и проценту); остальные статусы (обход ссылки, проверка, готово, ошибка и т.д.) показываются текстом по-прежнему.
- `docs/ui-kit.md` обновлён (рецепт карточки задачи и кнопки). GUI перезапущен (PID 19984).
- Замечание: «Проверить хэши» на недокачанной задаче … перевела её в «ошибка» (2 файла «отсутствует» — есть только `.part`) — кнопка «Продолжить» показывается только для «пауза» и пропала; вопрос вынесен пользователю (фикс: показывать «Продолжить» и для Failed + verify-only на незавершённых задачах не ломать статус).

## 28.12.2026 — макет B: цвета круглой кнопки в тёмной теме (сессия 8, доп. 20)
- Утверждён вариант B (круглая кнопка 30×30 справа по центру карточки задачи); `sketches/task-toggle-b.html` — светлая тема как утверждено + три варианта цветов кнопки для тёмной темы: 1) приподнятая (фон #2c323d, рамка #4a5468, иконка светлая, hover — жёлтая); 2) нейтральная кнопка с жёлтой иконкой (#ffdb4d); 3) жёлтая заливка с тёмной иконкой (как primary). Открыто в предпросмотре на выбор.

## 28.12.2026 — макеты кнопки «Пауза / Продолжить» в списке задач (сессия 8, доп. 19)
- `sketches/task-toggle.html`: три варианта тугл-иконки в карточке задачи слева (светлая и тёмная темы, кликабельно): A — ghost-иконка 22×22 в строке рядом с %; B — круглая кнопка 30×30 в отдельной колонке справа по центру карточки; C — иконка только у выбранной карточки и при наведении. Иконки: ⏸ (качается) / ▶ (пауза); клик по иконке не выбирает задачу (stop_propagation), действие через `act("Пауза: …")` / `act("Продолжено: …")`, кнопки в детали остаются. Открыто в панели предпросмотра на утверждение.

## 28.12.2026 — подключение в полоске журнала; журнал свёрнут по умолчанию с запоминанием (сессия 8, доп. 18)
- Плашка «Подключение к ЯД» убрана из шапки и перенесена в полоску журнала (справа от «ЖУРНАЛ · N», `max_w 520`). Клик по полоске только сворачивает/разворачивает журнал; по ПКМ на подключении — меню «Проверить подключение» (`request_connection` через `cx.entity()`) и «Показать IP»/«Скрыть IP».
- `AppSettings.log_open` (`#[serde(default)]`, по умолчанию `false` — журнал свёрнут) + `SettingsPatch.log_open`; `toggle_log` сразу переключает и сохраняет через `PATCH /api/v1/settings`; в `Root::new` состояние берётся из настроек.
- Проверка: тесты yd-core 10, yd-service 3+3 зелёные; через API `log_open` по умолчанию false, PATCH true/false работает; GUI перезапущен (PID 60964). `docs/ui-kit.md` обновлён.

## 28.12.2026 — шапка в одну панель: ссылка и кнопки рядом с названием (сессия 8, доп. 17)
- Подпись «публичные ссылки: Яндекс.Диск и Облако Mail.ru» под Yadirust убрана.
- Строка добавления (`render_add_bar`) удалена: поле ссылки (`w(px(390.))`, короткий placeholder «Публичная ссылка: disk.yandex.ru/d/… или cloud.mail.ru/…»), кнопки «Выбрать папку…» (чип пути с «×» при выборе, `max_w 220`) и «Скачать» теперь в шапке справа от названия; подсказка «Куда скачивать…» убрана. Плашка подключения сжата до `max_w 360`; после кнопок — растяжка, подключение, «Настройки».
- `docs/ui-kit.md`: каркас окна и рецепт шапки обновлены. Сборка чистая, GUI перезапущен (PID 61148).

## 28.12.2026 — снятие фокуса с поля ввода по клику мимо (сессия 8, доп. 16)
- Корень окна (`#root`) получил `on_mouse_down(MouseButton::Left)` → `window.blur(cx)`: клик по любому месту вне полей снимает подсветку/курсор. Поля ввода (url, папка настроек, токен, переименование) обёрнуты в `div().id("…-wrap")` с `stop_propagation` на mouse down, чтобы клик по самому полю не всплывал до корня. `docs/ui-kit.md` дополнен рецептом. Сборка чистая, GUI перезапущен (PID 51436).

## 28.12.2026 — проверка хэшей: всегда включена, галка перенесена в настройки с подсказкой (сессия 8, доп. 15)
- Убрана галочка «Проверять хэш» из строки добавления (задача создаётся с проверкой из настроек; в журнал: «Задача создана: … (проверка хэшей вкл/выкл)»).
- «Настройки» → секция «Целостность файлов»: чекбокс «Проверять хэши при скачивании (SHA-256 / MD5)» (общая настройка `verify_after_download`, по умолчанию включена), сохранение через `PATCH /api/v1/settings`, запись в журнал «Проверка хэшей при скачивании включена/выключена».
- Над галкой — всплывающая подсказка при наведении (`.on_hover` через `cx.entity().update`, абсолютная плашка над строкой): зачем можно выключить — устаревший/неверный хэш в метаданных, очень слабый ПК.
- `docs/ui-kit.md`: обновлён рецепт чекбокса, добавлен рецепт всплывающей подсказки. Сборка чистая, GUI перезапущен (PID 58656), `yd settings` → «проверять хэши: да».

## 28.12.2026 — UI-кит Yadirust (сессия 8, доп. 14)
- `docs/ui-kit.md`: палитра `Pal` (светлая/тёмная), маппинг токенов gpui-component (`override_palette`, квирки `colors.input`/`colors.background`/`button*`), типографика/отступы/радиусы, каркас окна, рецепты компонентов из `yd-app` (шапка, кнопки, прогресс, карточки статистики, список задач, таблица файлов, журнал, поля ввода и Enter, модалки, тикер/скорости, ссылки) и чек-лист для новой фичи в GUI. Скилл `yadirust-dev` ссылается на этот файл.

## 28.12.2026 — контраст полей ввода и кнопок: вариант 1 (сессия 8, доп. 13)
- `override_palette()` переведён на утверждённый вариант 1 «рамка + приподнятое поле»: `colors.background` в светлой теме = `#ffffff` (из него gpui-component красит фон полей), `colors.input` = рамка полей и обычных кнопок (`#c3c9d6` светлая / `#3a4150` тёмная; в тёмной фон поля = input с прозрачностью 0.7), обычные кнопки: `#ffffff` / `#262b34`, hover/active `#f1f3f8`/`#e8ebf2` и `#2f3542`/`#3a4150`; danger — мягкая красная (`#fdeceb`/`#3a2224`, текст `#b93a30`/`#ff8a80`); primary и ring — акцент. Поля `Pal.input_bg` заменены на `field_bg_light`, `field_border`, `button_bg/hover/active`, `danger_bg/hover/active/fg`.
- Сборка чистая, GUI перезапущен (PID 40400).

## 28.12.2026 — макет: контраст полей ввода и кнопок (сессия 8, доп. 13)
- Причина: gpui-component берёт фон и рамку поля из одного токена `colors.input` (в светлой поле красится в `colors.background` = цвет окна, рамка = `input`), а у обычной кнопки фон = `colors.button`, рамка = `colors.input`; наши значения совпадали с фоном → поля и кнопки в тёмных «Настройках» сливались.
- `sketches/inputs.html`: «сейчас» + 3 варианта палитры в светлой и тёмной темах (поля в строке добавления и в «Настройках», кнопки обычные/primary/danger/активная). Рекомендация — вариант 1 «рамка + приподнятое поле» (светлая: белое поле + рамка #c3c9d6; тёмная: поле #232830, кнопки #262b34, рамка #3a4150; фокус — акцент). Открыто в панели предпросмотра на утверждение.

## 28.12.2026 — инструкция «Как получить токен?» в настройках (сессия 8, доп. 12)
- В «Настройках» → «Аккаунт Яндекс.Диска» (не подключён) — кнопка «Как получить токен?»: раскрывает пошаговую инструкцию (создать приложение oauth.yandex.ru/client/new с доступом «Доступ к Диску» и Redirect URI `https://oauth.yandex.ru/verification_code` → скопировать ClientID → открыть `oauth.yandex.ru/authorize?response_type=token&client_id=…` → взять `access_token` из адресной строки → вставить и сохранить). Ссылка на создание приложения кликабельна (открывается в браузере); пояснение про хранение в диспетчере учётных данных Windows и удаление.
- Поле `token_help_open` (по умолчанию свёрнуто), сборка чистая, GUI перезапущен (PID 51640).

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