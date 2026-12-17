use std::io;

mod app;
mod cache;
mod config;
mod crypto;
mod reports;
mod utils;

use crate::config::{pause_console, AppConfig};

// ─── Entry Point ──────────────────────────────────────────────────────────────

fn main() -> io::Result<()> {
    println!("=== Tree Dupe Scanner ===");

    let cfg = AppConfig::load()?;

    if let Err(e) = rayon::ThreadPoolBuilder::new()
        .num_threads(cfg.jobs)
        .build_global()
    {
        eprintln!(
            "Warning: could not configure Rayon thread pool ({}); using default.",
            e
        );
    }

    let result = app::run(&cfg);

    if cfg.is_graphical_double_click {
        pause_console();
    }

    result
}
