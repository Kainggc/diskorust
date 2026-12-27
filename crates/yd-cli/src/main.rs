//! `yd` — опциональный тонкий CLI над контрольным API запущенного GUI.
//!
//! Реализация — этап 12 (после GUI и MCP). Пока только контракт команд.

use clap::{Parser, Subcommand};
use std::path::PathBuf;
use yd_core::AppPaths;

#[derive(Parser, Debug)]
#[command(name = "yd", version, about = "CLI для YaDisk Rust (через запущенное приложение)")]
struct Args {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand, Debug)]
enum Cmd {
    /// Статус приложения и движка.
    Status,
    /// Список задач.
    List,
    /// Скачать публичную ссылку.
    Download {
        url: String,
        dest_dir: PathBuf,
        #[arg(long)]
        concurrency: Option<usize>,
    },
    /// Проверить хэши файлов задачи (verify-only).
    Verify { task_id: String },
    /// Выгрузить локальные пути на свой Диск.
    Upload {
        #[arg(required = true)]
        paths: Vec<PathBuf>,
        dest_dir: String,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    let control_json = AppPaths::resolve().control_json();

    // Этап 12: вызовы ControlClient; сейчас — понятная заглушка.
    match args.cmd {
        Cmd::Status => {
            println!("control.json: {}", control_json.display());
            anyhow::bail!("yd-cli: ещё не реализован (этап 12)")
        }
        _ => anyhow::bail!("yd-cli: ещё не реализован (этап 12)"),
    }
}
