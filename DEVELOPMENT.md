# Diskorust — разработка

Служебный документ для разработки (пользовательское описание — в [README.md](README.md)).

## Документы проекта

- Спецификации поведения (контракт для кода и тестов): [specs/](specs/README.md)
- Требования: [REQUIREMENTS.md](REQUIREMENTS.md)
- Архитектура и план: [PLAN.md](PLAN.md)
- Задачи: [TASKS.md](TASKS.md)
- Журнал работ: [PROGRESS.md](PROGRESS.md)
- История версий: [CHANGELOG.md](CHANGELOG.md)
- UI-кит (правила интерфейса GUI): [docs/ui-kit.md](docs/ui-kit.md)
- MCP-примеры: [docs/mcp-examples.md](docs/mcp-examples.md)

## Сборка (Windows)

```bash
rustup show           # нужна цепочка stable-x86_64-pc-windows-msvc
cargo check --workspace
cargo test --workspace
cargo run -p yd-app   # окно GUI (diskorust.exe)
```

Release-сборка и архив:

```bash
cargo build --release -p yd-app -p yd-cli -p yd-mcp
# dist/diskorust-<версия>-win64.zip: diskorust.exe, diskorust-mcp.exe, diskorust-cli.exe,
# README.md, CHANGELOG.md, LICENSE, docs/mcp-examples.md
```

## Сборка (macOS)

Требуется Xcode / Command Line Tools и закреплённая цепочка Rust из `rust-toolchain.toml` (`1.100.0`, компоненты `clippy`, `rustfmt`):

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release --workspace
scripts/package-macos.sh --skip-build
# Результат: dist/Diskorust.app (ad-hoc codesign), dist/diskorust-<версия>-macos-<arch>.dmg и dist/SHA256SUMS-macos-<arch>.txt
```

Особенности macOS-порта:

- Хранилище данных по умолчанию — `~/Library/Application Support/Diskorust` (вне `.app`-бандла, с правами `0600` на `control.json`); переопределяется `DISKORUST_DATA_DIR` или файлом-маркером `diskorust.portable` рядом с бинарём вне `.app`.
- OAuth-токен, refresh-токен и Client secret хранятся в одной записи связки ключей macOS (`diskorust`/`yandex-oauth-bundle`) через `keyring` (`apple-native-keyring-store`) с кэшем в памяти; все тесты `yd-service` изолированы (`persist_token = false`) и не обращаются к системному Keychain.
- Выгрузка на Яндекс.Диск использует отдельный `upload_http` клиент с `DEFAULT_UPLOAD_READ_TIMEOUT = 300s` и переполучением upload-ссылки при сетевом обрыве/HTTP 400 одиночного `PUT`.
- Единственный экземпляр на папку данных обеспечивается файловой блокировкой `File::try_lock` (`.diskorust.lock`), а при выходе (`on_app_quit`) `control.json` гарантированно удаляется.
- Звуковые уведомления работают через `/usr/bin/afplay` (системные `/System/Library/Sounds/{Glass,Basso}.aiff` или пользовательские `.wav`/`.aiff`/`.caf`/`.mp3`/`.m4a`).
- Файловые диалоги используют асинхронный `rfd::AsyncFileDialog` (без блокировки главного потока AppKit), открытие ссылок и папок в Finder — через нативные `gpui` API (`open_url` / `open_with_system`), меню приложения и сочетания `⌘Q`/`⌘W`/`⌘C`/`⌘V`/`⌘X`/`⌘A`/`⌘Z` настроены в `yd-app`.
- Учтены особенности APFS: регистронезависимые ключи коллизий (`path_key`, `normalize_key`, `path_is_within`) и ограничение длины имени компонента в 255 байт UTF-8 (с запасом под `.part`).
- В `.github/workflows/ci.yml` и `.github/workflows/release.yml` добавлены macOS-джобы (`macos-15`), автоматически собирающие и прикладывающие `diskorust-<версия>-macos-arm64.dmg` и `SHA256SUMS-macos-arm64.txt` к GitHub Release.

## Проверка зависимостей и CI

Версия Rust закреплена в `rust-toolchain.toml` (`1.100.0`, компоненты clippy/rustfmt)
и продублирована в workflow; обновлять их вместе.

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo deny check         # ворота: уязвимости, лицензии, бан-лист, источники (deny.toml)
```

`deny.toml` проверяет граф зависимостей Windows-сборки (`x86_64-pc-windows-msvc`).
Локально по желанию можно запускать `cargo audit` (`.cargo/audit.toml` игнорирует
информационные unmaintained-советники `paste`/`ttf-parser`/`chrono` и Linux-only `zbus`).
В CI (`.github/workflows/ci.yml`) действия закреплены по SHA коммита, `permissions: contents: read`;
запускаются форматирование, тесты, clippy и `cargo deny check` (как единые ворота
по зависимостям — отдельный `cargo audit` в CI не используется).

## Релиз и поставка (`.github/workflows/release.yml`)

Workflow запускается на тег `v*` (или вручную через `workflow_dispatch` с полем `tag`) и:

1. проходит те же ворота (fmt, clippy, tests, `cargo deny check`);
2. собирает `target/release/{diskorust,diskorust-cli,diskorust-mcp}.exe`;
3. генерирует CycloneDX SBOM (`cargo cyclonedx`): `sbom-app.cdx.json`, `sbom-cli.cdx.json`,
   `sbom-mcp.cdx.json`;
4. опционально подписывает exe (см. ниже, если заданы секреты подписи);
5. упаковывает `diskorust-<версия>-win64.zip` (бинари, README, CHANGELOG, LICENSE,
   docs/mcp-examples.md, SBOM) и пишет `SHA256SUMS.txt` (SHA-256 архива и SBOM);
6. создаёт GitHub artifact attestation (`actions/attest-build-provenance`) для архива
   и `SHA256SUMS.txt` (проверка: `gh attestation verify <файл> -R redgitor/diskorust`);
7. прикрепляет архив, `SHA256SUMS.txt` и SBOM к GitHub Release (и в artifacts); заголовок и описание релиза берутся из раздела `CHANGELOG.md` для версии тега.

В свойствах `diskorust.exe`, `diskorust-cli.exe`, `diskorust-mcp.exe` встроены версия,
описание, продукт и автор (`winresource` в `build.rs`).

### Подпись exe (Authenticode)

Сертификат не хранится в репозитории. Для публичного OSS-проекта рекомендуются
Azure Trusted Signing или SignPath for OSS (секреты и подпись на стороне сервиса);
в этом workflow предусмотрена также подпись через PFX-секрет GitHub:
`DISKORUST_SIGN_PFX_BASE64` (base64 от .pfx) и `DISKORUST_SIGN_PFX_PASSWORD`.
Если секрет не задан — шаг подписи пропускается с сообщением, релиз собирается неподписанным.

Локальная подпись — `scripts/sign-release.ps1` (SHA-256 + timestamp, затем проверка
через `Get-AuthenticodeSignature`):

```powershell
$env:DISKORUST_SIGN_PFX = "C:\\certs\\diskorust.pfx"
$env:DISKORUST_SIGN_PFX_PASSWORD = "..."   # не хранить в git/истории
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\\sign-release.ps1
```

Вместо PFX можно указать отпечаток сертификата из `CurrentUser\\My`:
`$env:DISKORUST_SIGN_THUMBPRINT = "..."`. Проверить наличие signtool и среды без
подписи: `... scripts\\sign-release.ps1 -CheckOnly`.

## Крейты

| Крейт | Назначение |
|---|---|
| `yd-core` | доменные типы, хранилище redb (чистый Rust), настройки |
| `yd-api` | REST-клиент API Яндекс.Диска и Облака Mail.ru, OAuth, проверка обновлений |
| `yd-engine` | движок загрузок/выгрузки: очередь, воркеры, Range-докачка, хэши |
| `yd-service` | AppService + контрольный HTTP API (loopback) + клиент |
| `yd-app` | GUI (GPUI, `gpui-kit`) |
| `yd-mcp` | MCP-сервер stdio (`rmcp`) |
| `yd-cli` | CLI (бинарь `diskorust-cli.exe`) |

## Бинари

- `diskorust.exe` — приложение (GUI, владелец store + движка, поднимает loopback API).
- `diskorust-cli.exe` — CLI через `ControlClient` к запущенному приложению.
- `diskorust-mcp.exe` — MCP-сервер (stdio) через `ControlClient`; запускается MCP-хостом.
