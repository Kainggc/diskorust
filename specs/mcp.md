# MCP-сервер (`yadirust-mcp.exe`)

Область: `yd-mcp`. ID: **M-1…**. Транспорт — stdio (JSON-RPC MCP), работа через `ControlClient` к запущенному `yadirust.exe`; без запущенного приложения инструменты возвращают ошибку подключения.

- **M-1. Запуск.** Аргумент `--control-file <путь>` — путь к `control.json` (по умолчанию рядом с `yadirust.exe`, портативно; переопределяется `YADIRUST_DATA_DIR`). По умолчанию MCP-сервер **только на чтение**: изменяющие инструменты подключаются флагом `--allow-write`; локальные пути (`yd_add_download.dest_dir`, `yd_add_upload.paths`) допускаются только внутри папки загрузок по умолчанию или дополнительных папок `--allow-path <DIR>` (повторяемый аргумент, только абсолютные пути). Секретов в аргументах и логах нет; токен локального API читается только из `control.json`.
  Проверка: `references/mcp-stdio-probe.md` (проба по stdio), `default_mode_is_read_only`, живая проверка.
- **M-2. Состав: 8 читающих инструментов по умолчанию, 17 с `--allow-write`, протокол MCP 2026-07-28.** Зависимость `rmcp 3.17.1`; поддерживаются stateless-запросы `2026-07-28` (без `initialize`, `tools/list` с `_meta` protocolVersion/clientCapabilities, `resultType`) и старый lifecycle для совместимости. У каждого инструмента есть `title` и аннотации `readOnlyHint`/`destructiveHint`/`idempotentHint`/`openWorldHint` (опасные: `yd_add_upload` destructive+openWorld, `yd_add_download` destructive+openWorld, `yd_remove_task`/`yd_cancel_task` destructive). Читающие: `yd_get_status`, `yd_list_tasks`, `yd_get_task`, `yd_get_account`, `yd_list_remote`, `yd_get_settings`, `yd_check_updates`, `yd_get_connection`. С `--allow-write` добавляются: `yd_add_download`, `yd_add_upload`, `yd_rename_task`, `yd_pause_task`, `yd_resume_task`, `yd_cancel_task`, `yd_verify_task`, `yd_skip_files`, `yd_remove_task`.
  Проверка: `tools/list` по stdio (в т.ч. stateless `2026-07-28`), `tools_have_annotations_and_paging_params`, `default_mode_is_read_only`, живая end-to-end проверка.
- **M-3. Контракты инструментов:**
  - `yd_add_download(url, dest_dir?, concurrency?, verify?)` → `task_id` (`202`); прогресс — через `yd_get_task`. `dest_dir` — только абсолютный путь внутри разрешённых корней (M-7); не указан — папка загрузок по умолчанию.
  - `yd_add_upload(paths, dest_dir, overwrite?, concurrency?)` → `task_id`; без токена — ошибка. Каждый путь — абсолютный внутри разрешённых корней (M-7); `dest_dir` на Диске — удалённый путь.
  - `yd_get_task(id, only_failed?, offset?, limit?)` → деталь задачи с окном файлов `offset..offset+limit` (`total/offset/limit` в ответе; по умолчанию 100, максимум 1000, `0` — все файлы); `yd_list_tasks()` → список задач.
  - `yd_skip_files(id, indices, skipped)` — «не скачивать»/вернуть (правила D-11…D-12).
  - `yd_rename_task(id, title?)`, `yd_pause_task`, `yd_resume_task`, `yd_cancel_task`, `yd_verify_task`, `yd_remove_task` — то же, что одноимённые операции API/CLI (E-4…E-8).
  - `yd_get_account` — логин/занято/всего (нужен токен); `yd_list_remote(path?, limit?, offset?)` — листинг своего Диска (limit ≤ 1000).
  - `yd_get_settings` — настройки; секрет всегда `null` + `oauth_client_secret_set` (A-6).
  - `yd_check_updates` — `UpdateStatus`; `yd_get_connection` — IP/страна/город/провайдер «глазами Яндекса».
  Проверка: живая проверка полного цикла upload → publish (CLI) → download → verify → remove; `docs/mcp-examples.md`.
- **M-4. Чего в MCP нет (осознанно).** Публикации/снятия с публикации (это GUI или `yadirust-cli publish|unpublish`) и удаления файлов на самом Диске. Удаление задачи в MCP удаляет только запись задачи и `.part` (E-7).
  Проверка: `tools/list`.
- **M-5. Примеры для пользователя.** `docs/mcp-examples.md` — сценарии с репликами и именами инструментов; при изменении состава/контрактов инструментов файл обновляется в том же коммите.
  Проверка: сверка `docs/mcp-examples.md` с `tools/list`.

- **M-6. Недоверенные данные.** Строковые поля ответов (названия задач и имена файлов из публичных ссылок, пути, сообщения об ошибках, описания релизов) — недоверенные данные: MCP-сервер очищает управляющие и bidi-символы (заменяет пробелом) и в общих инструкциях + описаниях инструментов явно говорит агенту считать их данными, а не инструкциями (защита от prompt injection).
  Проверка: `clean_text_removes_controls_and_bidi`, `clean_json_scrubs_nested_untrusted_strings`.
- **M-7. Запись только по флагу, локальные пути — в разрешённых папках.** Без `--allow-write` 9 изменяющих инструментов отключены в `ToolRouter` (не видны в `tools/list` и не вызываются). С `--allow-write` `yd_add_download.dest_dir` и `yd_add_upload.paths` проверяются: путь абсолютный, без `..`, канонически (с раскрытием симлинков/джанкшенов) внутри папки загрузок по умолчанию из настроек (`SettingsResponse.default_dest_dir`) или папок `--allow-path <DIR>`; иначе — ошибка до создания задачи. `yd_add_download` помечен `destructiveHint=true`. Это барьер от случайных/внедрённых путей, а не песочница ОС; хост всё равно должен подтверждать destructive-вызовы (аннотации — подсказка).
  Проверка: `default_mode_is_read_only`, `local_paths_are_limited_to_allowed_roots`, `tools_have_annotations_and_paging_params`.
