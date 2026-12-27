# PROGRESS.md — журнал (новые записи сверху)

## 28.12.2026 — исследование и каркас (сессия 1)
- Прочитан IDEA.md; требования уточнены сообщением автора (7 фич + вопрос про CLI + эскизы на утверждение).
- Проверено окружение: rustc/cargo 1.100.0, `x86_64-pc-windows-msvc`; папка не была git-репозиторием.
- Исследовано (crates.io, docs.rs, сайт API Яндекса):
  - `gpui-kit 1.1.0` — фасад: официальный GPUI (снимок Zed `gpui-pre 0.3.16`) + `gpui-component` + ассеты; выбран для GUI. Альтернативы: `gpui 0.3.0` напрямую, `gpui-ce`, `open-gpui`.
  - `rmcp 3.17.0` (features: server, transport-io, macros, schemars) — MCP stdio.
  - `reqwest 0.13.5` (features json, stream, rustls), `tokio 1.55.1`, `axum 0.8.9`, `clap 4.6.10`, `md-5 0.11`, `sha2 0.11`, `wiremock 0.6.5`.
  - Хранилище: выбран `redb 5` (чистый Rust) вместо `rusqlite`/SQLite — Автор потребовал «никакого C».
  - REST API Диска: public resources meta (пагинация limit/offset), public download href; upload href → PUT; download href ограничен по времени; OAuth device flow («код подтверждения», `verification_url`).
  - Python-прототип StealthBadger747/YandexDiskDownloader: пул воркеров на файл, `.part`, Range-докачка, verify md5/sha256, рекурсия, verify-only.
- Написаны PLAN.md, REQUIREMENTS.md, TASKS.md, PROGRESS.md, README.md, каркас workspace.
- Автор: Redgitor Petrov; лицензия GPL-3.0 (LICENSE, gnu.org/licenses/gpl-3.0.txt).
- Проверено: `cargo check` и `cargo test` для yd-core/yd-api/yd-engine/yd-service/yd-mcp/yd-cli — зелёные, 20 тестов (Store redb roundtrip, разбор ссылок, wiremock-тесты API, хэши, control.json).
- Проверено: `cargo check -p yd-app` — gpui-kit 1.1 собирается на этой машине (1m24s, предупреждения только про ещё не использованные зависимости-заглушки).

## Не проверено
- GUI-окно GPUI на этой машине ещё не запускалось (только `cargo check`; окно не открывал, чтобы не мешать рендеру в Premiere).
- Реальные запросы к API Яндекс.Диска не выполнялись.
- MCP-сервер с реальным клиентом не проверялся.
- OAuth device flow не проверялся; client_id не получен.
