# Выгрузка на свой Яндекс.Диск и публичные ссылки

Область: `yd-engine::upload`, `AppService::{create_upload, publish_task, unpublish_task, publish_path, create_remote_folder}`, `yd-api::{upload_href, upload_put, publish, unpublish, resource_public}`. ID: **U-1…**.

- **U-1. Нужен подключённый аккаунт.** Выгрузка, создание папок на Диске, публикация требуют OAuth-токена; без него — ошибка ввода 400 («аккаунт… не подключён»).
  Проверка: `engine::tests::upload_requires_token`, `control_api::upload_file_via_control_api`.
- **U-2. Локальные пути и дерево.** Относительные пути превращаются в абсолютные; папки обходятся рекурсивно, вложенные каталоги (включая пустые) создаются на Диске; симлинки не обходятся. `FileEntry.local_rel` у выгрузки — абсолютный локальный путь, `remote_path` — путь на Диске.
  Проверка: `upload::tests::upload_folder_and_file_recursively`, живая проверка (папка с подпапкой).
- **U-3. Папка назначения.** `dest_dir` на Диске (`/` или `/backups`), пути файлов = `join_remote(dest_dir, имя локального корня/подпуть)`. Папка создаётся при необходимости (`PUT /v1/disk/resources`).
  Проверка: `upload_folder_and_file_recursively`, `service` (join_remote).
- **U-4. Перезапись и конфликт 409.** `overwrite=true`: `GET upload?overwrite=true` → PUT поверх. `overwrite=false` (по умолчанию): если файл уже есть на Диске (409), статус файла `AlreadyExists` — он считается готовым (прогресс 100 %, входит в `done_files`, не ошибка), повторный запуск (`resume`) `Done`/`AlreadyExists` не перегружает.
  Проверка: `upload::tests::overwrite_false_skips_existing_files`, `upload_folder_and_file_recursively`.
- **U-5. Загрузка PUT без докачки.** На каждый файл — свежий `upload_href(path, overwrite)`, затем `PUT` тела целиком потоком (чанки 256 КБ, прогресс в `bytes_done`/`done_bytes`); повторы — с новым href и сбросом счётчиков файла. Прерывание на паузе сохраняет задачу (`Paused`), продолжение перезапускает незавершённые файлы с нуля.
  Проверка: `upload::tests::retries_on_503_and_expired_href`, `pause_and_resume_upload`.
- **U-6. Публичная ссылка.** Только для `TaskKind::Upload` в статусе `Completed`; цель публикации — каждый корень задачи (`join_remote(dest_dir, имя корня)`): `PUT /v1/disk/resources/publish`, затем `GET /v1/disk/resources?path=&fields=public_key,public_url` (сам PUT ссылку не возвращает). Результат `PublicLink {path, url, public_key}` сохраняется в `state.db` (таблица `public_links`, task_id → JSON), переживает перезапуск; `GET /api/v1/tasks/{id}/publish` отдаёт сохранённые ссылки без обращения к Яндексу.
  Проверка: `client::tests::publish_unpublish_and_public_fields`, `control_api` (publish), живая проверка (`https://yadi.sk/i/…`).
- **U-7. Снятие с публикации.** `PUT /v1/disk/resources/unpublish` по каждому пути; сохранённые ссылки задачи удаляются; после снятия публичный API отдаёт 404. Удаление задачи (`remove`) также удаляет сохранённые ссылки.
  Проверка: живая проверка (`unpublish` → публичный API 404).
- **U-8. Новая папка на Диске из GUI/API.** `PUT /api/v1/remote {path}` создаёт папку (`PUT /v1/disk/resources`); 409 (уже есть) — не ошибка.
  Проверка: `create_remote_folder`, живая проверка.
- **U-9. Открытие ссылки.** GUI открывает ссылку в браузере только если она начинается с `http://` или `https://`.
  Проверка: код `open_url` (вручную).
