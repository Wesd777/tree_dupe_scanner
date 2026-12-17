use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

use indicatif::{ProgressBar, ProgressStyle};

use crate::cache::{extract_mtime_ns, normalize_path_key, HashCache};
use crate::config::AppConfig;
use crate::crypto::{compute_hash_with_buf, CHUNK_SIZE};
use crate::reports::{
    generate_dupes_output, generate_tree_output, generate_tsv_output, sorted_duplicate_groups,
};
use crate::utils::{get_unique_filename, should_skip_entry};

fn normalize_extensions(raw: &[String]) -> HashSet<String> {
    raw.iter()
        .map(|s| s.trim().trim_start_matches('.').to_lowercase())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Execute the full scan pipeline: walk → size-group → parallel hash → report.
pub fn run(cfg: &AppConfig) -> io::Result<()> {
    let start_time = std::time::Instant::now();
    let target_dir = cfg.target_dir.as_path();
    let output_dir = Some(cfg.output_dir.as_path());
    let cache_db_path = cfg.cache_db.as_deref();
    let algo = cfg.algo;

    let mut hash_cache = cache_db_path.and_then(|db_path| match HashCache::open(db_path) {
        Ok(cache) => Some(cache),
        Err(e) => {
            eprintln!(
                "Warning: could not open hash cache at {} ({}); continuing without cache.",
                db_path.display(),
                e
            );
            None
        }
    });

    // Extension filter: user-supplied list or built-in media defaults.
    let media_extensions: HashSet<String> = if cfg.types.is_empty() {
        [
            "jpg", "jpeg", "png", "gif", "bmp", "tiff", "webp", "mp4", "mkv", "avi", "mov", "flv",
            "wmv", "webm", "mp3", "wav", "flac", "ogg", "m4a", "aac",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect()
    } else {
        normalize_extensions(&cfg.types)
    };

    let dir_name = target_dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "root".to_string());

    println!("Scanning directory and indexing files by byte size...");

    // Single-pass walk: collect (size, mtime_ns, path) for matching extensions.
    let file_entries: Vec<(u64, Option<i64>, PathBuf)> = WalkDir::new(target_dir)
        .into_iter()
        .filter_entry(|entry| !should_skip_entry(entry.path(), output_dir, cache_db_path))
        .filter_map(|e| e.ok())
        .filter(|entry| {
            if !entry.file_type().is_file() {
                return false;
            }
            entry
                .path()
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|ext| {
                    media_extensions
                        .iter()
                        .any(|allowed| ext.eq_ignore_ascii_case(allowed))
                })
        })
        .filter_map(|entry| {
            let meta = entry.metadata().ok()?;
            Some((
                meta.len(),
                extract_mtime_ns(&meta),
                entry.path().to_path_buf(),
            ))
        })
        .collect();

    let discovered_count = file_entries.len();

    // `size_map` owns all `PathBuf`s for the remainder of `run`, allowing borrowed `&Path` maps.
    let mut size_map: HashMap<PathBuf, (u64, Option<i64>)> =
        HashMap::with_capacity(discovered_count);
    for (size, mtime_ns, path) in file_entries {
        size_map.insert(path, (size, mtime_ns));
    }

    let mut files_by_size: HashMap<u64, Vec<(Option<i64>, &Path)>> =
        HashMap::with_capacity(discovered_count);
    for (path, &(size, mtime_ns)) in &size_map {
        files_by_size
            .entry(size)
            .or_default()
            .push((mtime_ns, path.as_path()));
    }

    // Partition duplicate candidates into cache hits and cache misses.
    let mut hash_map: HashMap<String, Vec<&Path>> = HashMap::new();
    let mut cache_misses: Vec<(u64, Option<i64>, &Path)> = Vec::new();
    let mut cached_hit_count: usize = 0;

    for (size, items) in files_by_size {
        if items.len() <= 1 {
            continue;
        }
        for (mtime_ns, path) in items {
            if let Some(cached_hash) = hash_cache
                .as_ref()
                .and_then(|c| c.get_if_fresh(path, size, mtime_ns, algo))
            {
                hash_map
                    .entry(cached_hash.to_owned())
                    .or_default()
                    .push(path);
                cached_hit_count += 1;
            } else {
                cache_misses.push((size, mtime_ns, path));
            }
        }
    }

    let total_candidates = cached_hit_count + cache_misses.len();
    println!(
        "Found {} total files. {} size-matched candidates ({} cached, {} to hash)...",
        discovered_count,
        total_candidates,
        cached_hit_count,
        cache_misses.len()
    );

    let progress = ProgressBar::new(cache_misses.len() as u64);
    let style = ProgressStyle::with_template(
        "{bar:40.cyan/blue} {pos}/{len} ({percent}%) [{elapsed_precise}]",
    );
    progress.set_style(match style {
        Ok(s) => s.progress_chars("=>-"),
        Err(_) => ProgressStyle::with_template("{bar} {pos}/{len}")
            .unwrap_or_else(|_| ProgressStyle::default_bar()),
    });

    // Lock-free Rayon fold/reduce with one reusable 4 MiB scratch buffer per worker thread.
    let newly_hashed: Vec<(String, u64, Option<i64>, &Path)> = cache_misses
        .into_par_iter()
        .map_init(
            || vec![0u8; CHUNK_SIZE],
            |scratch_buf, (size, mtime_ns, path)| {
                if let Ok(hash_hex) = compute_hash_with_buf(path, algo, scratch_buf) {
                    progress.inc(1);
                    Some((hash_hex, size, mtime_ns, path))
                } else {
                    None
                }
            },
        )
        .flatten()
        .collect();

    progress.finish_with_message("Hashing complete.");

    let mut cache_records: Vec<(String, u64, i64, String)> = Vec::with_capacity(newly_hashed.len());
    for (hash, size, mtime_ns, path) in newly_hashed {
        if let Some(ts) = mtime_ns {
            cache_records.push((normalize_path_key(path), size, ts, hash.clone()));
        }
        hash_map.entry(hash).or_default().push(path);
    }

    if let Some(ref mut cache) = hash_cache {
        if let Err(e) = cache.upsert_batch(algo, &cache_records) {
            eprintln!("Warning: failed to update hash cache ({}).", e);
        }
    }

    let dup_groups = sorted_duplicate_groups(&hash_map, &size_map);
    let dupes_file_count: usize = dup_groups.iter().map(|(_, _, paths)| paths.len()).sum();
    let dupes_group_count = dup_groups.len();

    let tree_filename = get_unique_filename(output_dir, &dir_name, "tree_output", "txt");
    let tsv_filename = get_unique_filename(output_dir, &dir_name, "output", "csv");
    let dupes_filename = get_unique_filename(output_dir, &dir_name, "DupesQ", "txt");

    println!("Generating report files...");

    generate_tree_output(
        target_dir,
        &hash_map,
        &size_map,
        output_dir,
        cache_db_path,
        &tree_filename,
    )?;
    if dupes_group_count > 0 {
        generate_tsv_output(&dup_groups, &size_map, &tsv_filename, algo.label())?;
    }
    generate_dupes_output(&dup_groups, &size_map, &dupes_filename, algo.label())?;

    let total_secs = start_time.elapsed().as_secs();
    let hours = total_secs / 3600;
    let minutes = (total_secs % 3600) / 60;
    let seconds = total_secs % 60;

    println!(
        "\nAll operations completed successfully in {:02}:{:02}:{:02}:",
        hours, minutes, seconds
    );
    println!(
        " -> {} duplicate files in {} group(s) ({} served from cache)",
        dupes_file_count, dupes_group_count, cached_hit_count
    );
    println!(" -> Tree layout: {}", tree_filename.display());
    if dupes_group_count > 0 {
        println!(" -> TSV Registry: {}", tsv_filename.display());
    }
    println!(" -> Duplicates:  {}", dupes_filename.display());
    println!();

    Ok(())
}
