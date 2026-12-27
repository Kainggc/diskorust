//! `yadisk-mcp` — MCP-сервер (stdio), тонкий мост к контрольному API
//! запущенного GUI (`yd-app`).
//!
//! Инструменты v1 (этап 11): yd_list_tasks, yd_get_task, yd_add_download,
//! yd_add_upload, yd_pause_task, yd_resume_task, yd_cancel_task,
//! yd_verify_task, yd_remove_task, yd_get_account, yd_list_remote, yd_get_status.
//!
//! Подключение в MCP-хосте (Hermes / Claude Desktop):
//! `{"command": "yadisk-mcp.exe"}`.

use clap::Parser;
use std::path::PathBuf;
use yd_core::AppPaths;

#[derive(Parser, Debug)]
#[command(name = "yadisk-mcp", version, about = "MCP-сервер для YaDisk Rust (stdio)")]
struct Args {
    /// Путь к control.json запущенного приложения (по умолчанию в APPDATA).
    #[arg(long)]
    control_file: Option<PathBuf>,

    /// Показать подсказку по подключению и выйти.
    #[arg(long)]
    info: bool,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    let control_file = args
        .control_file
        .unwrap_or_else(|| AppPaths::resolve().control_json());

    if args.info {
        println!("MCP-сервер YaDisk Rust (stdio).");
        println!("control.json: {}", control_file.display());
        println!("Подключение в MCP-хосте: {{\"command\": \"<путь>\\yadisk-mcp.exe\"}}");
        return Ok(());
    }

    // Этап 11: rmcp stdio-сервер с инструментами из doc-комментария.
    anyhow::bail!("yadisk-mcp: MCP-сервер ещё не реализован (этап 11 плана)")
}
