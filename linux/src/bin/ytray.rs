use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use ytray_core::{engine::Engine, models::ComputerUseSettings, paths};

mod cli;
mod ui;

fn main() {
    let options = cli::Options::parse(std::env::args().skip(1));
    if options.help {
        cli::print_help();
        return;
    }
    if options.version {
        println!("YTray {} (linux)", ytray_core::VERSION);
        return;
    }
    if let Some(directory) = options.data_dir.clone() {
        std::env::set_var("YTRAY_DATA_DIR", directory);
    }
    if let Err(error) = paths::ensure_data_dirs() {
        eprintln!("无法创建数据目录：{error}");
        std::process::exit(1);
    }
    let data_dir = paths::data_dir();
    let engine = match Engine::load(data_dir.clone()) {
        Ok(engine) => Arc::new(Mutex::new(engine)),
        Err(error) => {
            eprintln!("无法加载状态：{error}");
            std::process::exit(1);
        }
    };
    if let Some(command) = options.command.clone() {
        std::process::exit(cli::run_command(&engine, &command));
    }
    if let Err(error) = ui::run(engine, data_dir, options.hidden) {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

/// Shared helper for diagnostics: desktop tools are opt-in for MCP callers, but
/// an explicit CLI invocation is itself the user's opt-in.
pub fn enable_desktop_for_cli(engine: &mut Engine) {
    engine.state.computer_use.enabled = true;
    if engine.state.computer_use.input_backend.is_none() {
        engine.state.computer_use = ComputerUseSettings {
            enabled: true,
            input_backend: std::env::var("YTRAY_INPUT_BACKEND").ok(),
            screen_backend: std::env::var("YTRAY_SCREEN_BACKEND").ok(),
        };
    }
}

pub fn default_data_dir() -> PathBuf {
    paths::data_dir()
}
