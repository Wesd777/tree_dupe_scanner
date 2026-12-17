//! SQLite-backed file hash cache using `rusqlite` (`bundled`).
//!
//! Stores one row per file with separate columns for `xxh128` and `sha1` so
//! unchanged files can be skipped across runs without duplicating path/metadata.

use rusqlite::{params, Connection, Result as SqlResult};
use std::collections::HashMap;
use std::fs::{self, Metadata};
use std::path::Path;
use std::time::UNIX_EPOCH;

use crate::crypto::HashAlgorithm;

#[derive(Debug, Clone)]
pub struct CachedEntry {
    pub size: u64,
    pub mtime_ns: i64,
    pub xxh128: Option<String>,
    pub sha1: Option<String>,
}

impl CachedEntry {
    pub fn hash_for(&self, algo: HashAlgorithm) -> Option<&str> {
        match algo {
            HashAlgorithm::Xxh128 => self.xxh128.as_deref(),
            HashAlgorithm::Sha1 => self.sha1.as_deref(),
        }
    }
}

pub struct HashCache {
    conn: Connection,
    entries: HashMap<String, CachedEntry>,
}

impl HashCache {
    /// Open (or initialize) the SQLite cache and load all cached file metadata into memory.
    pub fn open(db_path: &Path) -> SqlResult<Self> {
        if let Some(parent) = db_path.parent() {
            if !parent.as_os_str().is_empty() {
                let _ = fs::create_dir_all(parent);
            }
        }

        let conn = Connection::open(db_path)?;

        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA temp_store = MEMORY;
             CREATE TABLE IF NOT EXISTS file_hashes (
                 path      TEXT PRIMARY KEY,
                 size      INTEGER NOT NULL,
                 mtime_ns  INTEGER NOT NULL,
                 xxh128    TEXT,
                 sha1      TEXT
             ) WITHOUT ROWID;",
        )?;

        let mut entries = HashMap::new();
        {
            let mut stmt =
                conn.prepare("SELECT path, size, mtime_ns, xxh128, sha1 FROM file_hashes")?;

            let rows = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    CachedEntry {
                        size: row.get::<_, i64>(1)? as u64,
                        mtime_ns: row.get::<_, i64>(2)?,
                        xxh128: row.get::<_, Option<String>>(3)?,
                        sha1: row.get::<_, Option<String>>(4)?,
                    },
                ))
            })?;

            for row in rows.flatten() {
                entries.insert(normalize_str_key(&row.0), row.1);
            }
        }

        Ok(Self { conn, entries })
    }

    /// Return the cached digest for `algo` if `size` and `mtime_ns` still match on disk.
    pub fn get_if_fresh(
        &self,
        path: &Path,
        size: u64,
        mtime_ns: Option<i64>,
        algo: HashAlgorithm,
    ) -> Option<&str> {
        let current_mtime = mtime_ns?;
        let key = normalize_path_key(path);
        let cached = self.entries.get(&key)?;

        if cached.size == size && cached.mtime_ns == current_mtime {
            cached.hash_for(algo)
        } else {
            None
        }
    }

    /// Persist newly hashed files in a single atomic transaction.
    ///
    /// - If `size` and `mtime_ns` match an existing row, preserves the other algorithm's hash.
    /// - If `size` or `mtime_ns` changed, clears the stale hash for the other algorithm.
    pub fn upsert_batch(
        &mut self,
        algo: HashAlgorithm,
        records: &[(String, u64, i64, String)],
    ) -> SqlResult<()> {
        if records.is_empty() {
            return Ok(());
        }

        let sql = match algo {
            HashAlgorithm::Xxh128 => {
                "INSERT INTO file_hashes (path, size, mtime_ns, xxh128, sha1)
                 VALUES (?1, ?2, ?3, ?4, NULL)
                 ON CONFLICT(path) DO UPDATE SET
                     sha1     = CASE WHEN file_hashes.size = excluded.size AND file_hashes.mtime_ns = excluded.mtime_ns THEN file_hashes.sha1 ELSE NULL END,
                     size     = excluded.size,
                     mtime_ns = excluded.mtime_ns,
                     xxh128   = excluded.xxh128"
            }
            HashAlgorithm::Sha1 => {
                "INSERT INTO file_hashes (path, size, mtime_ns, xxh128, sha1)
                 VALUES (?1, ?2, ?3, NULL, ?4)
                 ON CONFLICT(path) DO UPDATE SET
                     xxh128   = CASE WHEN file_hashes.size = excluded.size AND file_hashes.mtime_ns = excluded.mtime_ns THEN file_hashes.xxh128 ELSE NULL END,
                     size     = excluded.size,
                     mtime_ns = excluded.mtime_ns,
                     sha1     = excluded.sha1"
            }
        };

        let tx = self.conn.transaction()?;
        {
            let mut stmt = tx.prepare_cached(sql)?;
            for (path_key, size, mtime_ns, hash) in records {
                stmt.execute(params![path_key, *size as i64, mtime_ns, hash])?;
            }
        }
        tx.commit()
    }
}

/// Normalize path separators (`\` -> `/`) for consistent cross-platform keys.
pub fn normalize_path_key(path: &Path) -> String {
    normalize_str_key(&path.to_string_lossy())
}

fn normalize_str_key(raw: &str) -> String {
    raw.replace('\\', "/")
}

/// Extract last-modified timestamp as nanoseconds relative (+/-) to Unix epoch.
pub fn extract_mtime_ns(meta: &Metadata) -> Option<i64> {
    let modified = meta.modified().ok()?;
    let (ns, sign) = if modified >= UNIX_EPOCH {
        (
            modified.duration_since(UNIX_EPOCH).ok()?.as_nanos() as i128,
            1,
        )
    } else {
        (
            UNIX_EPOCH.duration_since(modified).ok()?.as_nanos() as i128,
            -1,
        )
    };
    i64::try_from(ns * sign).ok()
}
