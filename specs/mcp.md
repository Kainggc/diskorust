# MCP-сервер (`yadirust-mcp.exe`)

Область: `yd-mcp`. ID: **M-1…**. Транспорт — stdio (JSON-RPC MCP), работа через `ControlClient` к запущенному `yadirust.exe`; без запущенного приложения инструменты возвращают ошибку подключения.

- **M-1. Запуск.** Аргумент `--control-file <путь>` — путь к `control.json` (по умолчанию ищется стандартно). Секретов в аргументах и логах нет; токен локального API читается только из `control.json`.
  Проверка: `references/mcp-stdio-probe.md` (проба по stdio), живая проверка.
- **M-2. Состав: 17 инструментов.** `yd_get_status`, `yd_list_tasks`, `yd_get_task`, `yd_add_download`, `yd_add_upload`, `yd_rename_task`, `yd_pause_task`, `yd_resume_task`, `yd_cancel_task`, `yd_verify_task`, `yd_skip_files`, `yd_remove_task`, `yd_get_account`, `yd_list_remote`, `yd_get_settings`, `yd_check_updates`, `yd_get_connection`.
  Проверка: `tools/list` по stdio, живая end-to-end проверка.
- **M-3. Контракты инструментов:**
  - `yd_add_download(url, dest_dir?, concurrency?, verify?)` → `task_id` (`202`); прогресс — через `yd_get_task`.
  - `yd_add_upload(paths, dest_dir, overwrite?, concurrency?)` → `task_id`; без токена — ошибка.
  - `yd_get_task(id, only_failed?)` → деталь задачи со списком файлов; `yd_list_tasks()` → список задач.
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
