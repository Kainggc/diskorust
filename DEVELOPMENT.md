# Yadirust — разработка

Служебный документ для разработки (пользовательское описание — в [README.md](README.md)).

## Документы проекта

- Спецификации поведения (контракт для кода и тестов): [specs/](specs/README.md)
- Идея и фичи: [IDEA.md](IDEA.md)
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
cargo run -p yd-app   # окно GUI (yadirust.exe)
```

Release-сборка и архив:

```bash
cargo build --release -p yd-app -p yd-cli -p yd-mcp
# dist/yadirust-<версия>-win64.zip: yadirust.exe, yadirust-mcp.exe, yadirust-cli.exe,
# README.md, CHANGELOG.md, LICENSE, docs/mcp-examples.md
```

## Проверка зависимостей и CI

```bash
cargo audit              # уязвимости RustSec (настройки — .cargo/audit.toml)
cargo deny check         # уязвимости, лицензии, бан-лист, источники (deny.toml)
cargo clippy --workspace --all-targets -- -D warnings
```

`deny.toml` проверяет граф зависимостей Windows-сборки (`x86_64-pc-windows-msvc`).
Advisories «unmaintained» для транзитивных крейтов (`paste`, `ttf-parser`, `chrono` в `rmcp`)
перечислены в `.cargo/audit.toml` с причинами; обновление ждёт апстрим GPUI/`rmcp`.
В CI (`.github/workflows/ci.yml`) действия закреплены по SHA коммита,
запускаются тесты, clippy, `cargo audit` и `cargo deny check`.

## Подпись exe (Authenticode, опционально)

Подпись убирает предупреждения SmartScreen, но требует code-signing сертификата
(в репозиторий и в CI он не кладётся). Скрипт `scripts/sign-release.ps1` подписывает
`yadirust.exe`, `yadirust-mcp.exe`, `yadirust-cli.exe` из `target/release`
(SHA-256 + timestamp, затем проверяет подпись через `Get-AuthenticodeSignature`):

```powershell
$env:YADIRUST_SIGN_PFX = "C:\certs\yadirust.pfx"
$env:YADIRUST_SIGN_PFX_PASSWORD = "..."   # не хранить в git/истории
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\sign-release.ps1
```

Вместо PFX можно указать отпечаток сертификата из `CurrentUser\My`:
`$env:YADIRUST_SIGN_THUMBPRINT = "..."`. Проверить наличие signtool и среды без
подписи: `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\sign-release.ps1 -CheckOnly`.
Если сертификата нет — релиз собирается неподписанным (как раньше).

## Крейты

| Крейт | Назначение |
|---|---|
| `yd-core` | доменные типы, хранилище redb (чистый Rust), настройки |
| `yd-api` | REST-клиент API Яндекс.Диска и Облака Mail.ru, OAuth, проверка обновлений |
| `yd-engine` | движок загрузок/выгрузки: очередь, воркеры, Range-докачка, хэши |
| `yd-service` | AppService + контрольный HTTP API (loopback) + клиент |
| `yd-app` | GUI (GPUI, `gpui-kit`) |
| `yd-mcp` | MCP-сервер stdio (`rmcp`) |
| `yd-cli` | CLI (бинарь `yadirust-cli.exe`) |

## Бинари

- `yadirust.exe` — приложение (GUI, владелец store + движка, поднимает loopback API).
- `yadirust-cli.exe` — CLI через `ControlClient` к запущенному приложению.
- `yadirust-mcp.exe` — MCP-сервер (stdio) через `ControlClient`; запускается MCP-хостом.
