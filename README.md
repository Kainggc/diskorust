# Yadirust

Клиент Яндекс.Диска и Облака Mail.ru на Rust + GPUI: загрузка по публичным ссылкам (пофайлово, многопоточно, с докачкой и проверкой хэшей), загрузка файлов на свой диск, MCP-сервер для ИИ-агентов.

Портативный: все данные (`state.db`, `control.json`, `logs\`) хранятся рядом с программой; старые данные из `%APPDATA%\YaDiskRust` переносятся при первом запуске.

Автор: Redgitor Petrov · Лицензия: GPL-3.0 ([LICENSE](LICENSE))

- Идея и фичи: [IDEA.md](IDEA.md)
- Требования: [REQUIREMENTS.md](REQUIREMENTS.md)
- Архитектура и план: [PLAN.md](PLAN.md)
- Задачи: [TASKS.md](TASKS.md) · Журнал: [PROGRESS.md](PROGRESS.md) · Изменения: [CHANGELOG.md](CHANGELOG.md)

## Сборка (Windows)

```bash
rustup show           # нужна цепочка stable-x86_64-pc-windows-msvc
cargo check --workspace
cargo test --workspace
cargo run -p yd-app   # окно GUI (yadirust.exe)
```

## Крейты

| Крейт | Назначение |
|---|---|
| `yd-core` | доменные типы, хранилище redb (чистый Rust), настройки |
| `yd-api` | REST-клиент API Яндекс.Диска |
| `yd-engine` | движок загрузок/выгрузки: очередь, воркеры, Range-докачка, хэши |
| `yd-service` | AppService + контрольный HTTP API (loopback) + клиент |
| `yd-app` | GUI (GPUI, `gpui-kit`) |
| `yd-mcp` | MCP-сервер stdio (`rmcp`) |
| `yd-cli` | опциональный тонкий CLI |