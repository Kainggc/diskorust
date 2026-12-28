# Состояния, переходы и операции движка

Область: `yd-core::model`, `yd-engine::engine` (рантайм задач, `handle`, `recover_on_startup`). ID: **E-1…**.

## Статусы

- **E-1. Статусы задачи (`TaskStatus`).** `Queued`, `Scanning` (обход ссылки/папки), `Running`, `Paused`, `Verifying`, `Completed`, `Failed`, `Canceled`. Активные: `Scanning | Running | Verifying`; терминальные: `Completed | Failed | Canceled`; **`Paused` — не терминальный** (возобновляется).
  Проверка: `model.rs` (`is_active`/`is_terminal`), тесты движка.
- **E-2. Статусы файла (`FileStatus`).** `Pending`, `Downloading`, `Uploading`, `Paused`, `Verifying`, `Done`, `Failed`, `Skipped`, `AlreadyExists`. В `state.db` хранятся u8 `0..8` в этом порядке; неизвестное значение читается как `Pending`. `Skipped` — только скачивание («не скачивать»), `AlreadyExists` — только выгрузка (файл уже на Диске, 409), оба считаются «не требуют работы» для соответствующих операций.
  Проверка: `file_status_to_u8`/`u8_to_file_status`, тесты `upload`/`download`.
- **E-3. Жизненный цикл скачивания.** Задача создаётся `Queued` → `Scanning` (сбор списка файлов и объёмов) → `Running` (воркеры по файлам) → `Completed` (все файлы `Done`/`Skipped`, либо выгрузка: `Done`/`AlreadyExists`), `Failed` (есть файлы с ошибкой/не завершены), `Paused` (пауза/остановка). Ошибка отдельного файла не роняет остальные: файл `Failed` с текстом ошибки, задача может завершиться `Failed`.
  Проверка: `download::tests::*`, `upload::tests::*`.
- **E-4. Пауза (`pause`).** Активные запросы прерываются, `.part` остаётся, задача и файлы → `Paused`. Для задачи без активного рантайма (например после перезапуска) активный статус в Store меняется на `Paused`.
  Проверка: `pause_and_resume_continues_from_part`, `pause_and_resume_upload`.
- **E-5. Возобновление (`resume`/`start`).** Скачивание: `Done` и `Skipped` сохраняются, `Pending/Paused/Failed` докачиваются с фактического размера `.part` (Range). Выгрузка: `Done` и `AlreadyExists` сохраняются, остальные запускаются заново целиком. Число потоков берётся из опции задачи или текущей настройки `concurrency` (1..=128) на момент старта/возобновления.
  Проверка: `resume_from_part_uses_range_and_verifies`, `recover_on_startup_marks_active_paused_and_resumes_from_part`, `upload::tests::pause_and_resume_upload`, `concurrency_limits_parallel_downloads`.
- **E-6. Отмена (`cancel`).** Задача → `Canceled`; если `keep_part_on_cancel=false`, `.part`-файлы не-`Done` файлов удаляются; при `true` (по умолчанию) остаются. В GUI отдельной кнопки «Отменить» нет.
  Проверка: `cancel_without_keep_part_removes_part_file`.
- **E-7. Удаление (`remove`).** Запись задачи и её файлов удаляется из Store; `.part`-файлы не-`Done` удаляются; скачанные готовые файлы на диске остаются; рантайм помечается `removed`, чтобы тикер и `finish()` не писали в Store после удаления. Сохранённые публичные ссылки задачи удаляются.
  Проверка: `remove_task_deletes_records_and_stops_download`.
- **E-8. Verify-only (проверка хэшей без сети).** Разрешена только для неактивной задачи и не для `Upload` (400). Если задача активна — no-op. Проверяются только полностью присутствующие файлы: `Done` и `Failed` без `.part`; недокачанные (`Pending`/`Paused`/с `.part`) не трогаются. Нет готовых файлов — 400. Все проверенные совпали: если задача не была завершена — итог `Paused` (не ошибка), иначе `Completed`; любое несовпадение или пропавший файл → `Failed` с ошибкой файла.
  Проверка: `verify_only_detects_mismatch_and_missing`, `hash_mismatch_fails_file_and_task`.
- **E-9. Восстановление после перезапуска (`recover_on_startup`).** Задачи в `Running/Scanning/Verifying` → `Paused`, файлы `Downloading`/`Verifying` → `Paused`; скачивание продолжается с `.part` по Range; прерванный обход публичной ссылки продолжается с чекпоинта — сохранённой папки и смещения страницы (D-4). Миграция: у задач выгрузки старые записи `Skipped` переводятся в `AlreadyExists`.
  Проверка: `recover_on_startup_marks_active_paused_and_resumes_from_part`, `download::scan_failure_saves_checkpoint_and_resume_continues_from_offset`, код `recover_on_startup`.
- **E-10. Порядок и параллельность.** Скачивание: файлы берутся из очереди в исходном порядке; выгрузка: файлы сортируются по размеру (крупные первыми). Число одновременных воркеров = `min(concurrency, число файлов)`; при нескольких задачах каждая держит свой пул.
  Проверка: `concurrency_limits_parallel_downloads`, код `start_download`/`start_upload`.
- **E-11. События движка.** Изменения задач/прогресса публикуются через `EngineEvent` (broadcast); GUI строит снимки по событиям, а не опросом redb в UI-потоке. Записи файлов при скачивании — `Durability::None` с периодическим `flush_dirty` (чекпоинты).
  Проверка: `snapshot_loop`, `many_files_download_fast_and_persist`.
