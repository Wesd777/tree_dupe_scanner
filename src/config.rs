use clap::Parser;
use is_terminal::IsTerminal;
use std::io::{self, Write};
use std::path::PathBuf;

use crate::crypto::HashAlgorithm;

// ─── CLI Arguments ────────────────────────────────────────────────────────────

#[derive(Parser, Debug, Default)]
#[command(version, author, about)]
pub struct Args {
    /// Path to the target directory
    #[arg(
        short,
        long,
        value_name = "DIR",
        conflicts_with = "positional_directory"
    )]
    pub directory: Option<PathBuf>,

    /// Positional path to the target directory (supports drag-and-drop or shorthand CLI invocation)
    #[arg(value_name = "DIR", hide = true)]
    pub positional_directory: Option<PathBuf>,

    /// Optional path to save report output files (defaults 'dupe_scans' folder in the target directory)
    #[arg(short, long, value_name = "OUTPUT_DIR")]
    pub output: Option<PathBuf>,

    /// Run in single-threaded minimum performance mode to save system resources
    #[arg(long)]
    pub min: bool,

    /// Number of Rayon worker threads (default: available_parallelism / 2)
    #[arg(short = 'j', long = "jobs", value_name = "N")]
    pub jobs: Option<usize>,

    /// Hash algorithm to use
    #[arg(long = "hash", visible_alias = "algo", value_name = "ALGO")]
    pub hash: Option<HashAlgorithm>,

    /// Custom file extensions to scan (comma-separated or repeated; e.g. --types mp4,mkv)
    #[arg(
        short = 't',
        long = "types",
        value_name = "EXTENSIONS",
        value_delimiter = ','
    )]
    pub types: Vec<String>,

    /// Optional path to the SQLite hash cache database (defaults to 'tree_dupe_cache.db' next to the executable)
    #[arg(long = "cache-db", value_name = "CACHE_DB")]
    pub cache_db: Option<PathBuf>,

    /// Disable reading and writing the SQLite hash cache
    #[arg(long = "no-cache")]
    pub no_cache: bool,
}

// ─── YAML Configuration ───────────────────────────────────────────────────────

#[derive(Debug, Default, serde::Deserialize)]
struct YamlConfig {
    #[serde(default)]
    hash_algorithm: Option<HashAlgorithm>,
    #[serde(default)]
    jobs: Option<usize>,
    #[serde(default)]
    min_mode: bool,
    #[serde(default)]
    output_dir: Option<PathBuf>,
    #[serde(default)]
    types: Vec<String>,
    #[serde(default)]
    cache_db: Option<PathBuf>,
    #[serde(default)]
    no_cache: bool,
}

/// Resolved runtime settings merged from CLI arguments, YAML config, and built-in defaults.
#[derive(Debug)]
pub struct AppConfig {
    pub target_dir: PathBuf,
    pub output_dir: PathBuf,
    pub types: Vec<String>,
    pub algo: HashAlgorithm,
    pub jobs: usize,
    pub cache_db: Option<PathBuf>,
    pub is_graphical_double_click: bool,
}

impl AppConfig {
    /// Parse CLI/GUI inputs, merge `tree_dupe_scanner.yaml`, and validate paths.
    pub fn load() -> io::Result<Self> {
        let standard_input_attached = io::stdin().is_terminal();
        let no_arguments_passed = std::env::args().len() == 1;
        let is_graphical_double_click = no_arguments_passed && standard_input_attached;

        let yaml = load_yaml_config();

        // Get the directory to process
        let args = if is_graphical_double_click {
            let Some(picked) = rfd::FileDialog::new().pick_folder() else {
                exit_with_error("No folder selected. Exiting.", true);
            };
            Args {
                directory: Some(picked),
                ..Args::default()
            }
        } else if no_arguments_passed {
            exit_with_error(
                "Error: This application must be run inside a terminal environment or double-clicked.\n\
                 Usage example: ./tree_dupe_scanner /path/to/scan",
                false,
            );
        } else {
            Args::parse()
        };

        let Some(raw_target_dir) = args.directory.or(args.positional_directory) else {
            exit_with_error(
                "Error: The following required arguments were not provided:\n  --directory <DIR> (or <DIR>)",
                is_graphical_double_click,
            );
        };

        if !raw_target_dir.is_dir() {
            exit_with_error(
                &format!(
                    "Error: Target path is not a directory or does not exist: {:?}",
                    raw_target_dir
                ),
                is_graphical_double_click,
            );
        }

        let target_dir = std::path::absolute(&raw_target_dir).unwrap_or(raw_target_dir);

        // Precedence: CLI > YAML > built-in defaults.
        let output_dir = std::path::absolute(
            args.output
                .or(yaml.output_dir)
                .unwrap_or_else(|| target_dir.join("dupe_scans")),
        )?;

        if !output_dir.exists() {
            std::fs::create_dir_all(&output_dir)?;
        }

        let algo = args
            .hash
            .or(yaml.hash_algorithm)
            .unwrap_or(HashAlgorithm::Xxh128);

        let configured_jobs = args
            .jobs
            .filter(|&j| j > 0)
            .or_else(|| yaml.jobs.filter(|&j| j > 0));

        let jobs = if args.min || yaml.min_mode {
            1
        } else if let Some(j) = configured_jobs {
            j
        } else {
            std::thread::available_parallelism()
                .map(|n| n.get() / 2)
                .unwrap_or(1)
                .max(1)
        };

        let types = if !args.types.is_empty() {
            args.types
        } else {
            yaml.types
        };

        let cache_db = if args.no_cache || yaml.no_cache {
            None
        } else {
            let raw_db = args
                .cache_db
                .or(yaml.cache_db)
                .unwrap_or_else(default_cache_db_path);
            Some(std::path::absolute(raw_db)?)
        };

        Ok(Self {
            target_dir,
            output_dir,
            types,
            algo,
            jobs,
            cache_db,
            is_graphical_double_click,
        })
    }
}

/// Load `tree_dupe_scanner.yaml` from the executable's directory first, then CWD.
/// No .yaml is ignored silently; malformed .yaml warns and falls back to defaults.
fn load_yaml_config() -> YamlConfig {
    let config_name = "tree_dupe_scanner.yaml";
    let mut candidates = Vec::with_capacity(2);

    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join(config_name));
        }
    }
    candidates.push(PathBuf::from(config_name));

    for path in &candidates {
        if !path.is_file() {
            continue;
        }
        let parsed = std::fs::read_to_string(path).and_then(|content| {
            serde_yaml::from_str::<YamlConfig>(&content).map_err(io::Error::other)
        });
        return match parsed {
            Ok(cfg) => cfg,
            Err(e) => {
                eprintln!(
                    "Warning: could not load config file {}: {}\nFalling back to defaults.",
                    path.display(),
                    e
                );
                YamlConfig::default()
            }
        };
    }

    YamlConfig::default()
}

fn default_cache_db_path() -> PathBuf {
    const DB_NAME: &str = "tree_dupe_cache.db";
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join(DB_NAME)))
        .unwrap_or_else(|| PathBuf::from(DB_NAME))
}

// ─── Helpers ──────────────────────────────────────────────────────────────────

/// Pause the console so Windows double-click users can read output before exit.
pub fn pause_console() {
    print!("\nPress Enter to exit...");
    let _ = io::stdout().flush();
    let mut tmp = String::new();
    let _ = io::stdin().read_line(&mut tmp);
}

fn exit_with_error(msg: &str, pause: bool) -> ! {
    eprintln!("{}", msg);
    if pause {
        pause_console();
    }
    std::process::exit(1);
}
