use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

use crate::utils::{format_size, should_skip_entry};

/// Returns duplicate groups (`len > 1`) sorted descending by total group size,
/// with each group's paths sorted descending by individual file size.
pub fn sorted_duplicate_groups<'a>(
    hash_map: &'a HashMap<String, Vec<&'a Path>>,
    size_map: &HashMap<PathBuf, (u64, Option<i64>)>,
) -> Vec<(&'a str, u64, Vec<&'a Path>)> {
    let mut groups: Vec<(&'a str, u64, Vec<&'a Path>)> = hash_map
        .iter()
        .filter(|(_, paths)| paths.len() > 1)
        .map(|(hash, paths)| {
            let mut sorted_paths: Vec<&'a Path> = paths.to_vec();
            // Deterministic ordering: by OS string bytes
            sorted_paths.sort_by_key(|p| {
                let size = size_map.get(*p).map(|(s, _)| *s).unwrap_or(0);
                (std::cmp::Reverse(size), p.as_os_str())
            });
            let total_size: u64 = sorted_paths
                .iter()
                .map(|p| size_map.get(*p).map(|(s, _)| *s).unwrap_or(0))
                .sum();
            (hash.as_str(), total_size, sorted_paths)
        })
        .collect();

    groups.sort_by_key(|a| std::cmp::Reverse(a.1));
    groups
}

/// Builds a structured plain-text tree where lines use the format: `filename : <hash> (size)`
pub fn generate_tree_output(
    root: &Path,
    hash_map: &HashMap<String, Vec<&Path>>,
    size_map: &HashMap<PathBuf, (u64, Option<i64>)>,
    output_dir: Option<&Path>,
    cache_db_path: Option<&Path>,
    output_path: &Path,
) -> io::Result<()> {
    let mut path_to_hash: HashMap<&Path, &str> = HashMap::with_capacity(hash_map.len() * 2);
    for (hash, paths) in hash_map {
        for path in paths {
            path_to_hash.insert(*path, hash.as_str());
        }
    }

    let file = File::create(output_path)?;
    let mut output = io::BufWriter::with_capacity(64 * 1024, file);

    for entry in WalkDir::new(root)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|entry| !should_skip_entry(entry.path(), output_dir, cache_db_path))
        .filter_map(|e| e.ok())
    {
        let path = entry.path();
        let depth = entry.depth();
        let indent = "  ".repeat(depth);
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy())
            .unwrap_or_default();

        if path.is_dir() {
            writeln!(output, "{}{}/", indent, name)?;
        } else if let Some(hash) = path_to_hash.get(path) {
            let size_str = size_map
                .get(path)
                .map(|(b, _)| format_size(*b))
                .unwrap_or_else(|| "0 B".to_string());
            writeln!(output, "{}{} : {} ({})", indent, name, hash, size_str)?;
        }
    }
    Ok(())
}

/// Generates a tab-separated table grouped by matching duplicate sets, largest group first.
pub fn generate_tsv_output(
    dup_groups: &[(&str, u64, Vec<&Path>)],
    size_map: &HashMap<PathBuf, (u64, Option<i64>)>,
    output_path: &Path,
    hash_label: &str,
) -> io::Result<()> {
    let mut output = io::BufWriter::with_capacity(64 * 1024, File::create(output_path)?);
    writeln!(output, "Size\tFile Path\t{}", hash_label)?;

    for (hash, _, sorted_paths) in dup_groups {
        for path in sorted_paths {
            let size_str = size_map
                .get(*path)
                .map(|(b, _)| format_size(*b))
                .unwrap_or_else(|| "0 B".to_string());
            writeln!(output, "{}\t{}\t{}", size_str, path.display(), hash)?;
        }
    }
    Ok(())
}

/// Filters and logs duplicate files into numbered groups.
pub fn generate_dupes_output(
    dup_groups: &[(&str, u64, Vec<&Path>)],
    size_map: &HashMap<PathBuf, (u64, Option<i64>)>,
    output_path: &Path,
    hash_label: &str,
) -> io::Result<()> {
    let mut output = io::BufWriter::with_capacity(64 * 1024, File::create(output_path)?);

    if dup_groups.is_empty() {
        writeln!(output, "No duplicate files found.")?;
        return Ok(());
    }

    for (index, (hash, total, sorted_paths)) in dup_groups.iter().enumerate() {
        let single_size: u64 = sorted_paths
            .first()
            .and_then(|p| size_map.get(*p).map(|(s, _)| *s))
            .unwrap_or(0);
        let savings = total.saturating_sub(single_size);

        writeln!(
            output,
            "Duplicate Group #{}: [{}: {}] (Total: {}) (Total Savings: {})",
            index,
            hash_label,
            hash,
            format_size(*total),
            format_size(savings)
        )?;

        for path in sorted_paths {
            let size_str = size_map
                .get(*path)
                .map(|(b, _)| format_size(*b))
                .unwrap_or_else(|| "0 B".to_string());
            writeln!(output, " -> {} ({})", path.display(), size_str)?;
        }
        writeln!(output)?;
    }
    Ok(())
}
