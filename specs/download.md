# Скачивание по публичным ссылкам

Область: `yd-api` (`link`, `client`, `mailru`), `yd-engine` (`download`, `scan`), `AppService::create_download`. ID: **D-1…**.

## Вход и распознавание ссылки

- **D-1. Поддерживаемые ссылки Яндекс.Диска.** `https://disk.yandex.ru/d/<key>`, `yadi.sk/d/<key>`, `disk.yandex.com/i/<key>` и поддомены `yandex.ru/.com/.by/.kz/.ua`; «голый» ключ превращается в `https://disk.yandex.ru/d/<ключ>`. Незнакомые хосты и мусор — ошибка ввода.
  Проверка: `link::tests::parses_common_links_to_normalized_url`, `accepts_bare_keys`, `rejects_garbage`, `detects_yandex_links`.
- **D-2. Ссылки Облака Mail.ru.** `https://cloud.mail.ru/public/<weblink>` (с вложенными путями и кириллицей) или «голый» weblink; выгрузка на Mail.ru не поддерживается (только скачивание).
  Проверка: `link::tests::detects_mailru_links`, `rejects_unknown_hosts`, `mailru::tests::encodes_weblink_and_path`.
- **D-3. Публичная ссылка Яндекса передаётся в API только полной ссылкой** (`public_key=https://disk.yandex.ru/d/…` или opaque-ключ из ответа API); короткий ключ даёт 404.
  Проверка: `client::tests::public_meta_parses_and_paginates`, живая проверка.

## Обход и имена файлов

- **D-4. Пофайловое скачивание с рекурсией.** Публичная папка обходится рекурсивно (BFS), списки листаются постранично; каждый файл скачивается отдельно, не архивом. Одиночный файл-ссылка даёт один файл без параметра `path`.
  Проверка: `download::folder_tree_downloads_recursively_with_pagination_and_hash`, `single_file_link_downloads_without_path_param`, `engine::tests::path_param_for_single_public_file_is_none`.
- **D-5. Дерево на диске.** `preserve_root_folder=true` (по умолчанию) — корневая папка ссылки сохраняется, иначе содержимое кладётся прямо в папку задачи; одиночный файл — `<папка задачи>/<санитизированное имя>`. Пустые папки на диск не создаются.
  Проверка: `folder_tree_downloads_recursively_with_pagination_and_hash`, `preserve_root_folder` в `settings.rs`.
- **D-6. Санитизация имён.** Каждый компонент пути (от API) проходит `sanitize_name`: недопустимые в Windows символы, `..`, хвостовые точки/пробелы, зарезервированные имена; коллизия после санитизации получает суффикс ` (N)`.
  Проверка: `engine::tests::sanitize_strips_windows_illegal_chars`, `folder_tree_…`.

## Загрузка файла, докачка, хэши, ретраи

- **D-7. Свежая ссылка на скачивание на каждую попытку/докачку.** Яндекс: `GET /v1/disk/public/resources/download` с `public_key` (+ `path`, кроме одиночного файла); Mail.ru: диспетчер `weblink_get` + `/<weblink>`. Запрос файла по `href` идёт **без** OAuth-токена. Для Mail.ru базовый URL файла поднимается до `https://` (при боевой https-базе клиента; http-моки тестов не переписываются).
  Проверка: `retries_on_503_and_expired_href`, `mailru::tests::file_url_base_is_upgraded_to_https`.
- **D-8. Докачка через `.part` и HTTP Range.** Данные пишутся в `<имя>.part`, при возобновлении используется `Range: bytes=<размер .part>-` (ожидается 206, допустимо 200 — тогда с начала); хэш префикса пересчитывается дохешированием. Файл переименовывается в итоговое имя только после успешной загрузки (и проверки хэша, если включена).
  Проверка: `resume_from_part_uses_range_and_verifies`, `pause_and_resume_continues_from_part`, `mailru_resume_from_part_uses_range`, `verify::tests::part_path_appends_suffix`.
- **D-9. Проверка хэшей.** SHA-256 предпочтительно, MD5 — если SHA-256 нет; Mail.ru — хэш «mrCloud» (`SHA1("mrCloud" + данные + размер)`, для коротких дополняется нулями до 20 байт hex). При `verify_after_download=true` хэш считается на лету; несовпадение → файл `Failed` с текстом «хэш не совпал…». При `verify_after_download=false` файл сохраняется без проверки.
  Проверка: `hash_mismatch_fails_file_and_task`, `mailru_hash_mismatch_and_retry_503`, `verify::tests::sha256_preferred_and_mismatch_detected`, `mrcloud_hash_known_vectors`, `model::tests::sha256_preferred_over_md5`.
- **D-10. Ретраи и таймауты.** Повторяются: сетевые ошибки, `429` (с `Retry-After`), `5xx`, протухший `403` на href (берётся новый href). Не повторяются: `404` и прочие 4xx. Молчание соединения дольше `DEFAULT_READ_TIMEOUT` (60 с) обрывает чтение ошибкой → попытка уходит в ретрай (connect timeout 15 с).
  Проверка: `retries_on_503_and_expired_href`, `non_retryable_404_fails_file_without_retries`, `client::stall_tests::stalled_response_body_times_out`, `mailru_not_found_fails_without_download_attempts`.

## Пропуск файлов («не скачивать»)

- **D-11. Пропуск файла.** Пользователь отмечает файл/папку «не скачивать» → статус файла `Skipped`; он исключается из `total_files`/`total_bytes`/`done_*` задачи, воркер его не качает (у активной задачи поток обрывается, `.part` удаляется). `Done`-файлы не трогаются.
  Проверка: `skip_file_then_enable_back_after_completion`, `service`/`control_api` (skip).
- **D-12. Возврат файла в очередь.** `Skipped` → `Pending`: у неактивной задачи (пауза/завершена/ошибка) сразу, у активной — отказ 400 («поставьте на паузу…»). Возврат в завершённой задаче включает «Докачать» (`can_resume`).
  Проверка: `skip_file_then_enable_back_after_completion`, `service`.
- **D-13. Счётчики пропущенного.** У задачи есть `skipped_files`/`skipped_bytes` (сумма по `Skipped`); при снятии/возврате пересчитываются; `total_files = done + pending + failed(+…)` без Skipped.
  Проверка: живая проверка на паузной задаче (skip уменьшает `total_bytes` ровно на размер файла, unskip возвращает).
