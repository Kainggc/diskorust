# Облако Mail.ru: анализ возможности скачивания и выгрузки

> **Решение автора (28.12.2026): скачивание по публичной ссылке — делаем (уже реализовано в `yd-api::mailru` + `yd-engine`), выгрузку — не делаем.**

## Проверено на живом сервисе (28.12.2026)

- `GET https://cloud.mail.ru/api/v2/folder?weblink=<пример_публичной_папки>&limit=5&offset=0&api=2` → 200: `body.name`, `body.count.{folders,files}`, `body.list[]` (`name, type: file|folder, size, hash, weblink, mtime`). Weblink элемента иерархический: `<корень>/<путь>/<имя>`.
- `GET .../api/v2/file?weblink=<weblink>&api=2` → 200 для файла (name/size/hash/weblink) и для папки (`type: folder`); для несуществующего — 404 `{"weblink":{"error":"not_exists"}}`; кривая ссылка — 400 `invalid`.
- `weblink` в query нужно передавать в UTF-8 percent-encoding (кириллица работает: `%D0%9F...`); в URL-пути скачивания — тоже UTF-8 percent-encoding, `/` сохраняется.
- `GET .../api/v2/dispatcher?api=2&email=<любой>&_=<ts>` → `body.weblink_get[0].url` (например `https://cloclo59.cloud.mail.ru/public/<token>/g/no`). Ссылка на файл: `<этот url>/<weblink>`. `tokens/download` теперь 403 (не нужен).
- Скачивание: `GET <url>/<weblink>` → **301** на подписанный `clocloNN.datacloudmail.ru/public/get/...`, **Range поддерживается**: `206 Partial Content`, `Content-Range: bytes 100-199/86527`, `Accept-Ranges: bytes`. Полный файл 86527 байт скачан без ошибок.
- Хэш «mrCloud» подтверждён: `SHA1("mrCloud" + содержимое + "86527")` совпал с `hash` из листинга (`D70465EB5132A86DFC5563C93F42A40C231D11BB`). Для файлов < 21 байта — содержимое, дополненное нулями до 20 байт, в hex.
- Не проверено: лимиты/капчи при массовом скачивании, срок жизни weblink_get-URL, поведение при 429.

Дата: 28.12.2026. Только анализ, кода нет.

## Коротко

- **Скачивание по публичной ссылке** (`cloud.mail.ru/public/<weblink>`) — реально без авторизации: HTTP API v2 отдаёт список и прямые ссылки на скачивание. Для нашей программы это второй «провайдер-загрузчик» (без логина) — по сложности как Яндекс, но с нюансами (хэш, токен на скачивание).
- **Выгрузка и управление своим облаком** — только через **неофициальный веб-API** (`cloud.mail.ru/api/v2/...`) с **cookie-сессией** и **CSRF-токеном** (`tokens/csrf`), вход через `auth.mail.ru` (пароль + 2FA/SMS-код). Официального документированного REST API для облака нет. Хрупко: при смене API или капче/2FA ломается.
- **Вывод:** в v1 не делать. Если очень хочется — сначала «только скачивание по публичной ссылке» (простой, низкий риск), а выгрузку — отдельным экспериментом и с пометкой «неофициально».

## Публичное скачивание (без логина)

Что нашли (исходники сообщества: gist dkuryakin «Download from cloudmail», PHP Cloud-Mail.Ru-Downloader, qna.habr 577488):

1. Публичная ссылка: `https://cloud.mail.ru/public/<weblink>/<имя>` (`weblink` вида `7kfT/gKXcJSSh6`).
2. Dispatcher: `GET https://cloud.mail.ru/api/v2/dispatcher?api=2&email=<любой логин mail.ru>&_=<ts>` → `body.weblink_get[0].url` — базовый URL веб-шлюза публичных ссылок (например `https://…/public`-подобный хост).
3. Листинг папки: `GET https://cloud.mail.ru/api/v2/folder?weblink=<weblink>&offset=0&limit=500&api=2` → `body`: `name`, `list` (item: `name`, `type` = file/folder, `size`, `weblink`, `mtime`, `hash`, `kind`), `count.{folders,files}`. Папки обходятся рекурсивно по `weblink`.
4. Прямая ссылка файла: `<weblink_get.url>/<weblink>?key=<token>`, где `token` из `GET https://cloud.mail.ru/api/v2/tokens/download` (отдаётся без авторизации, в теле JSON; в gist берут строку из ответа).
5. Хэш файла в листинге — **не** SHA-1 содержимого, а «mrCloud»: `SHA1("mrCloud" + content + decimal_size_string)` в uppercase hex (для файлов < 21 байта — hex-дополнение нулями; см. open-source сервер `pozitronik/tucha`, реализующий протокол v2). Для проверки хэшей в нашем движке нужен такой же алгоритм (одна функция).

Что неизвестно / нужно проверить на живом файле:
- Поддерживает ли шлюз **Range** (докачка) и `HEAD`/`Content-Length`; каковы лимиты параллельности.
- Срок жизни `key`-токена и ссылки; поведение при 429.
- Лимит публичного размера/трафика.

## Свой аккаунт (неофициальный web API v2)

Описание от сообщества (`kireevmp/mailru-cloud-api`, `PyMailCloud`, `vrag86/perl-mailru-cloud-api`, `tucha`):

- Авторизация: `POST https://auth.mail.ru/cgi-bin/auth` (`Login`, `Password`) → cookies; при 2FA — второй шаг `secstep` (`csrf`, `Login`, `AuthCode` из SMS/приложения). Дальше каждый запрос — с cookies и полем `token` = CSRF (`GET /api/v2/tokens/csrf`).
- Ключевые методы `https://cloud.mail.ru/api/v2/…`:
  - `GET dispatcher?token=…` → серверы загрузки (`upload`-хосты);
  - `GET folder?home=/путь` — листинг; `GET file?home=…` — мета;
  - загрузка: `PUT` файла (multipart) на `upload`-хост → возвращает хэш «mrCloud» и размер → `POST file/add` (`home`, `hash`, `size`, `conflict=rename`, `token`) — регистрация файла; `folder/add` — папка;
  - `POST file/publish` (`home`) → weblink (публичная ссылка); `file/unpublish`
  - `file/remove`, `file/move`, `file/copy`, `file/rename`, `batch` и др.
- Ограничение 2 ГБ на файл — встречается в старых клиентах (PyMailCloud прямо кидает ошибку > 2 ГБ; Go-клиент whiterm пишет «mail.ru limits file size to 2GB» как ограничение своей реализации на multipart). На 2018 год это могло быть ограничением API; актуально ли для 2 ТБ — **неизвестно**, надо проверять. Если лимит есть, выгрузка «2 ТБ» дробить файл нельзя (облако не соберёт), т.е. для больших файлов Mail.ru может не подойти.

## Риски

- Неофициальный API и веб-эндпоинты: могут поменяться без предупреждения; ToS/лимиты Mail.ru; возможна капча и обязательная 2FA.
- Хранение пароля от почты ради cookie-сессии — плохая идея; нужен сценарий «вход в отдельном окне/вручную получить cookie+csrf и хранить их, пока живут» — это уже встроенный браузер, чего мы избегаем.
- Публичное скачивание безопаснее (никаких учётных данных), но опирается на те же неофициальные эндпоинты (`api/v2/dispatcher`, `folder`, `tokens/download`).

## Оценка и рекомендация

| Часть | Реализуемо | Сложность | Риск |
|---|---|---|---|
| Публичное скачивание | Да (API v2, без логина) | Средняя: ~как Яндекс (листинг+dispatcher+Range не проверен), нужен mrCloud-хэш | Средний (неофициально) |
| Выгрузка/свой диск | Через веб-API с cookie+CSRF+2FA | Высокая (сессия, CSRF, 2FA, лимит 2 ГБ под вопросом, загрузка multipart) | Высокий |

Рекомендация: в v1 только Яндекс. Mail.ru — после v1, отдельным шагом: сначала обход публичной ссылки (провайдер в движке), затем — если Автор готов к ручному входу — экспериментальная выгрузка. Архитектуру `yd-engine` под второго провайдера можно расширить: вынести «источник» (Yandex/Mail.ru) в отдельный trait/модуль (сейчас `download.rs` завязан на `DiskClient`).

## Источники

- `kireevmp/mailru-cloud-api` — описание web API v2 (методы, авторизация, dispatcher, file/add, publish).
- gist `dkuryakin/71e53756c7c204013c85776da4eaa5f3` — публичное скачивание (folder?weblink, tokens/download, weblink_get).
- `qna.habr.com/q/577488` — dispatcher?api=2 → weblink_get[0].url → скачивание по публичной ссылке.
- `Geograph-us/Cloud-Mail.Ru-Downloader` — многопоточное публичное скачивание (PHP+aria2), без авторизации.
- `pozitronik/tucha` — open-source сервер, совместимый с web API v2: формулы хэша mrCloud, форматы.
- `mad-gooze/PyMailCloud`, `whiterm/cloud-mail-ru-cli` — лимит 2 ГБ в старых клиентах.