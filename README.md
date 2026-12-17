# Tree Dupe Scanner

[![License: MIT](https://img.shields.io/badge/license-MIT-750014)](LICENSE)

Command-line Rust tool that walks a folder tree & finds duplicate media files.
Easy-to-read reports show where the duplicates are, how big they are, and how much space can be reclaimed.

## Features
* ⚡ **Byte-Size Prefiltering & Fast XXH3-128 Hashing:** Scans and indexes file sizes from system metadata, hashing *only* files with matching byte sizes. Uses **XXH3 128-bit** (`xxh128`) by default for significant speedups, while retaining **SHA-1** (`sha1`) as an optional override.
* 💾 **Persistent SQLite Hash Cache:** Stores file sizes, modification timestamps, and both `xxh128` and `sha1` digests in a local embedded SQLite database (`tree_dupe_cache.db`) next to the executable so untouched files are skipped on subsequent runs.
* ⚙️ **YAML Configuration Support:** Optionally configure default settings in `tree_dupe_scanner.yaml` (placed next to the executable or in the current working directory), overridden at any time by CLI flags.
* 🛡 **Resource-Aware Throttling:** Automatically balances system stability by scaling onto half of available CPU cores (`available_parallelism / 2`, minimum 1) by default, with `-j` / `--jobs` and `--min` overrides.
* 🔢 **Log Rotation:** Automatically indexes filenames sequentially (e.g., `_1.txt`, `_2.txt`), preventing report log overwrites.
* 🗂 **Report Ordering:** Reports are grouped by duplicate set and sorted from the largest group to the smallest, so the most space-hungry duplicates appear first. The summary report also shows how much disk space you would save by keeping only one copy of each group.
* 📊 **Progress Bar:** Displays a color-coded progress bar showing candidate files hashed, percentage complete, and elapsed time.
* 📂 **Default File Types**
>        "jpg", "jpeg", "png", "gif", "bmp", "tiff", "webp", // Images
>        "mp4", "mkv", "avi", "mov", "flv", "wmv", "webm", // Videos
>        "mp3", "wav", "flac", "ogg", "m4a", "aac", // Audio

## Installation
* Rust release executables are standalone native machine code and do not require Rust, Cargo, or external SQLite libraries to be installed on the target machine. On Linux/macOS, ensure the binary has executable permissions (`chmod +x tree_dupe_scanner`).

## Usage
* Run from a terminal by passing the target directory positionally or with `-d` / `--directory`.
* *_Double-click_* (or drag-and-drop a folder onto the executable) opens a native folder picker dialog. **Untested on macOS.**

```bat
:: Windows Command Prompt / CMD

:: Standard Run (uses XXH3-128, balanced multi-threading, and local SQLite cache)
tree_dupe_scanner.exe "C:\path\to\target_directory"
tree_dupe_scanner.exe --directory "C:\path\to\target_directory"

:: Use SHA-1 instead of the default XXH3-128 algorithm
tree_dupe_scanner.exe -d "C:\path\to\target_directory" --hash sha1

:: Low Impact Run (forces single-threaded execution to save system resources)
tree_dupe_scanner.exe -d "C:\path\to\target_directory" --min

:: Custom Reports Output Destination & Custom Thread Count
tree_dupe_scanner.exe -d "C:\path\to\target_directory" --output "C:\path\to\logs" --jobs 4

:: Scan only specific file types
tree_dupe_scanner.exe -d "C:\path\to\target_directory" --types mp4,mkv,avi

:: Bypass the SQLite hash cache for a fresh full-file hash pass
tree_dupe_scanner.exe -d "C:\path\to\target_directory" --no-cache

:: Show help
tree_dupe_scanner.exe --help
```

```bash
# bash (Linux / macOS)

# Standard Run (uses XXH3-128, balanced multi-threading, and local SQLite cache)
./tree_dupe_scanner "path/to/target_directory"
./tree_dupe_scanner --directory "path/to/target_directory"

# Use SHA-1 instead of the default XXH3-128 algorithm
./tree_dupe_scanner -d "path/to/target_directory" --hash sha1

# Low Impact Run (forces single-threaded execution to save system resources)
./tree_dupe_scanner -d "path/to/target_directory" --min

# Custom Reports Output Destination & Custom Thread Count
./tree_dupe_scanner -d "path/to/target_directory" --output "path/to/output_folder" --jobs 4

# Scan only specific file types
./tree_dupe_scanner -d "path/to/target_directory" --types mp4,mkv,avi

# Bypass the SQLite hash cache for a fresh full-file hash pass
./tree_dupe_scanner -d "path/to/target_directory" --no-cache

# Show help
./tree_dupe_scanner --help
```

### CLI Arguments
* `<DIR>` or `-d, --directory <DIR>` — **Required (unless double-clicked).** The target directory path root to index and scan.
* `-o, --output <OUTPUT_DIR>` — *Optional.* Folder path to save the generated report output files. Defaults to a `dupe_scans` folder inside the target directory.
* `--hash, --algo <ALGO>` — *Optional.* Hashing algorithm to use: `xxh128` *(default)* or `sha1`.
* `-j, --jobs <N>` — *Optional.* Number of Rayon worker threads (`0` or omitted = auto: `available_parallelism / 2`, minimum `1`).
* `--min` — *Optional.* Forces execution into single-threaded minimum performance mode (overrides `--jobs`).
* `-t, --types <EXTENSIONS>` — *Optional.* Comma-separated or repeated list of file extensions to scan (e.g., `--types mp4,mkv` or `--types .JPG --types .PNG`). Defaults to built-in image, video, and audio formats.
* `--cache-db <CACHE_DB>` — *Optional.* Path to the SQLite hash cache database. Defaults to `tree_dupe_cache.db` next to the executable.
* `--no-cache` — *Optional.* Disables reading from and writing to the SQLite hash cache.

### Configuration File (`tree_dupe_scanner.yaml`)
Place an optional `tree_dupe_scanner.yaml` file next to the executable (or in your current working directory) to set default preferences. CLI flags always take precedence over YAML values.

```yaml
# Hashing algorithm: "xxh128" (default) or "sha1"
hash_algorithm: xxh128

# Number of threads (0 or null means auto: available_parallelism() / 2, min 1)
jobs: null

# Single-threaded minimum performance mode? (overrides jobs if set)
min_mode: false

# Output directory for reports (null = "<target_dir>/dupe_scans")
output_dir: null

# File extensions to scan (empty list = default media types)
types: []

# Path to SQLite hash cache database (null = "<exe_dir>/tree_dupe_cache.db")
cache_db: null

# Disable reading and writing the SQLite hash cache?
no_cache: false
```

### What You See While the App Is Working

The app prints a short status line when it starts, showing how many size-matched candidates were served from the SQLite cache versus how many need hashing. During the hashing phase, a **progress bar** appears in your terminal:

```
==>----->------------------------- 1,204/5,832 (20.6%) [00:00:07]
```
Reading it left to right:

| Part | What it means |
|---|---|
| `==>----->` | A visual bar that fills from left to right as files are processed. |
| `1,204/5,832` | How many uncached candidate files have been hashed so far, out of the total to hash. |
| `(20.6%)` | The percentage of the hashing work that is done. |
| `[00:00:07]` | Elapsed time since hashing started (`HH:MM:SS`). |

Upon completion, the bar is replaced by **"Hashing complete."** as the cache is updated and report files are written.

> *The progress bar only appears while uncached candidate files are being hashed. If all candidates hit the cache, hashing finishes immediately.*

## Generated Output Profiles

App writes up to three plain-text report files into your output folder. They are always numbered sequentially (e.g., `_1`, `_2`, …) so a new run never overwrites a previous one.

### 1. `<Folder>_tree_output_#.txt` — Folder map with duplicates

A visual directory tree, one entry per line. Folders appear as `FolderName/`. Only files that were flagged as duplicate candidates are listed, each shown as:

```
photo_copy.jpg : a3f2…9c1e (4.25 MB)
```

Folders and files are listed in alphabetical order, so you can find them as you would in your file explorer.

### 2. `<Folder>_output_#.csv` — Detailed duplicate registry

A tab-separated table with a header (`Size`, `File Path`, `XXH128` or `SHA-1`). Open in any spreadsheet program. Rows are grouped by duplicate set and sorted from the **largest total size to the smallest**.

*This file is automatically skipped if no duplicates are found.*

### 3. `<Folder>_DupesQ_#.txt` — Duplicate summary

A human-readable summary of every duplicate group, numbered starting at `#0`. Each group heading shows the active hash fingerprint (`XXH128` or `SHA-1`), the **total size**, and the **total savings** you would gain by keeping only one copy. Groups are ordered from the biggest total size down to the smallest.

If the scan finds no duplicates, the file simply contains the line: *No duplicate files found.*

## Changelog

### v0.3.0
* **XXH3-128 Default Hashing:** Switched the default hashing algorithm to 128-bit `XXH3` (`xxh128`) for substantially faster file hashing, while retaining `SHA-1` (`--hash sha1`).
* **Persistent SQLite Cache:** Added an embedded `rusqlite` cache (`tree_dupe_cache.db`) storing file size, modification timestamp, and both `xxh128` and `sha1` hashes to skip untouched files on repeat runs.
* **YAML Configuration:** Added `tree_dupe_scanner.yaml` support with CLI flag overrides (`--hash`, `--jobs`, `--cache-db`, `--no-cache`).
* **Code Refactoring & Edge-Case Hardening:** Extracted configuration parsing into `config.rs`, deduplicated traversal and reporting helpers, reduced memory allocations with borrowed paths and reusable 4 MiB buffers, and added Windows/macOS/Linux path and timestamp edge-case handling.
