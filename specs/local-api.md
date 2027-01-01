# Локальный HTTP API (loopback)

Область: `yd-service::{server, dto, client, control, service}`. ID: **A-1…**. GUI-процесс (`diskorust.exe`) — единственный владелец Store и движка; `diskorust-cli.exe` и `diskorust-mcp.exe` — тонкие клиенты `ControlClient`.

- **A-1. Привязка и авторизация.** Сервер слушает только `127.0.0.1` (порт выбирается ОС). Все маршруты требуют `Authorization: Bearer <token>`; токен — 256 бит (два UUID v4, 64 hex-символа); сравнение constant-time через `subtle` по SHA-256 обоих значений (без раннего выхода по длине/байтам); без/с неверным токеном — `401` с конвертом ошибки. CORS и cookie не используются.
  Проверка: `control_api::auth_required_and_status_ok`, `server::tests::token_compare`.
- **A-2. Обнаружение — `control.json`.** Рядом с `diskorust.exe` (или в `DISKORUST_DATA_DIR`) пишется `{api_version, port, token, pid}`; удаляется при штатной остановке, в том числе при выходе через закрытие окна: `cx.on_app_quit` в `yd-app` забирает `ControlServer` из слота, и его `Drop` останавливает сервер и удаляет `control.json`, чтобы CLI/MCP не видели мёртвый файл. Файл создаётся атомарно (temp-файл в той же папке + `MoveFileExW` с заменой; `file_acl::write_atomic_file`) с обычными наследуемыми от папки правами — owner-only DACL не ставится, чтобы после переустановки Windows новый пользователь мог заменить устаревший файл; см. S-6/N-26. Клиенты берут путь через свой `--control-file` или ищут рядом с собой/в своей папке данных.
  Проверка: `control::tests::control_info_roundtrip`, `control_api::client_download_default_folder_and_settings`, вручную (закрыть окно — `control.json` исчезает).
- **A-3. Конверт ошибок.** `{"error":{"code","message"}}`. Маппинг: `NotFound` → 404 `not_found`, `InvalidInput` → 400 `bad_request`, `CoreError::Api` → 502 `api_error`, прочее → 500 `internal`. Специальные коды: 401 `unauthorized`, 400 `bad_token` (только неверный/пустой токен), 500 `token_save_failed` (не удалось сохранить токен в диспетчере учётных данных), 400 `no_token`, 502 `yandex_api` (в т.ч. сеть/429/5xx при проверке токена), 502 `update_check_failed`.
  Проверка: `client_download_default_folder_and_settings`, `account_token_flow_and_remote_listing`.
- **A-4. Маршруты `/api/v1`:**

| Метод и путь | Назначение / тело / ответ |
|---|---|
| `GET /status` | `StatusResponse {app_version, api_version, pid, concurrency, active_tasks}` |
| `GET /queue` | очередь: `QueueStatus {limit, active, waiting}` — id активных (в порядке получения слота) и ожидающих (первая — следующая) |
| `POST /queue/pause-all` · `/resume-all` | пауза всех активных/ожидающих / продолжить все задачи на паузе → `QueueActionResponse {affected}` |
| `GET /tasks` | список `Task` (новые сверху) |
| `GET /tasks/{id}?offset=&limit=&only_failed=` | `TaskDetail {task, files, total, offset, limit}`; по умолчанию `limit=100` (окно), `limit=0` — явно весь список; `only_failed=1` — только проблемные |
| `DELETE /tasks/{id}` | удалить задачу (E-7) → `OkResponse` |
| `PATCH /tasks/{id}/title` | `{title}` (пусто/null — вернуть имя по умолчанию) → `TaskDetail` |
| `POST /tasks/{id}/pause` · `/resume` · `/cancel` · `/verify` | управление задачей (правила — E-4…E-8) |
| `POST /tasks/{id}/promote` | перенести ожидающую задачу в начало очереди → `OkResponse`; 400 — задача не в очереди |
| `POST /tasks/{id}/start-now` | запустить ожидающую задачу немедленно: тело `StartNowRequest {preempt_task_id?}` (если не указано — приостанавливается последняя получившая слот активная); ответ `StartNowResponse {preempted_task_id}` (`null` — слот был свободен); 400 — задача не в очереди/выбранная задача не активна |
| `POST /tasks/{id}/rescan` | проверить публичную ссылку на новые файлы и докачать их (D-16) → 200 `RescanResponse {added_files, total_files}`; 400 — не задача скачивания/отменена/повторный обход; 502 — ошибка API обхода |
| `POST /tasks/{id}/auto-rescan` | включить/выключить автопроверку новых файлов (D-17), тело `{enabled, interval_minutes?}` → 200 `Task`; 400 — не скачивание по публичной ссылке/отменена/интервал вне 1..=1440 |
| `POST /tasks/{id}/files/skip` | `{indices, skipped}` — «не скачивать» / вернуть (D-11…D-13) |
| `GET/POST/DELETE /tasks/{id}/publish` | сохранённые ссылки; опубликовать (`PublishResponse {links}`); снять с публикации (U-6, U-7) |
| `POST /downloads` | `CreateDownloadRequest {url, dest_dir?, concurrency?, verify?, …}` → `202 TaskAccepted {task_id}` |
| `POST /uploads` | `CreateUploadRequest {paths, dest_dir, overwrite?, concurrency?}` → `202 TaskAccepted` |
| `GET/PATCH /settings` | `SettingsResponse {settings, default_dest_dir, oauth_client_secret_set, google_api_key_set}` / `SettingsPatch` (S-2) |
| `GET /connection` | `ConnectionInfo` (IP/страна/город/провайдер «глазами Яндекса») |
| `GET /updates` | `UpdateStatus {current, latest, has_update, url, notes?, assets}` |
| `GET/DELETE /account` | `AccountResponse {connected, token_present, account?, auth_error, error?}`: 401/403 от Яндекса → `connected=false, auth_error=true`; сеть/429/5xx → `connected=token_present=true, error=Some(...), account=null` (не «не подключён») / отключить аккаунт (удалить токен) |
| `POST /account/token` | `{token}` — проверить и сохранить токен; ошибки: 400 `bad_token` (Яндекс отклонил), 500 `token_save_failed`, 502 `yandex_api` (сеть/429/5xx — не неверный токен) |
| `POST/GET /account/device` | запустить вход по коду / состояние `DeviceState`; `verification_url` только `https://oauth.yandex.ru/...`, `slow_down` увеличивает интервал опроса |
| `GET/PUT /remote` | содержимое папки на Диске (`?path=&limit=&offset=`) / создать папку `{path}` (U-8) |

  Проверка: `control_api::*`, `client::tests` в `yd-service`.
- **A-5. Окно файлов (`TaskDetail`).** `total` — сколько файлов подходит под фильтр; `files` — окно `offset..offset+limit`; по умолчанию `limit=100` (`DEFAULT_TASK_FILES_LIMIT`, чтобы у 100-тысячной задачи не отдавать мегабайты JSON); `limit=0` — без ограничения (весь список); `offset` за пределами — пустой список. Клиент всегда передаёт `offset`/`limit` явно (`get_task_page`; `get_task` — `limit=0` для совместимости). Поля `total/offset/limit` имеют `serde(default)` (совместимость со старыми ответами).
  Проверка: `service::tests::task_detail_page_returns_window_and_total`.
- **A-6. Секреты через API не уходят.** `GET/PATCH /settings` и MCP `yd_get_settings` всегда отдают `oauth_client_secret = null`, признак — `oauth_client_secret_set`; API-ключ Google в ответах отсутствует, признак — `google_api_key_set`. OAuth-токен через API не отдаётся никогда (только `token_present`/признак подключения).
  Проверка: `settings_api_does_not_leak_oauth_secret` (в т.ч. сырой JSON).
