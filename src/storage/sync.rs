//! Git-aware automatic staleness detection and incremental re-indexing.

use crate::error::Result;
use crate::parser::{display_language, language_for_path, parse_file};
use crate::security::{DEFAULT_MAX_FILE_SIZE, is_binary_file, is_secret_file, validate_path};
use crate::storage::db::{FilePayload, RepoDb, file_hash};
use crate::summarizer::summarize_symbols;
use chrono::Utc;
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::process::Command;

/// Default minimum interval in seconds between automatic git staleness checks.
///
/// Defaults to `0` (always check on CLI read so edits are visible immediately);
/// override with `MUNCHRS_SYNC_INTERVAL_SECS` on very large monorepos.
const DEFAULT_SYNC_INTERVAL_SECS: i64 = 0;

/// Maximum number of changed files re-indexed automatically on read queries.
pub const MAX_AUTO_SYNC_FILES: usize = 50;

fn sync_interval_secs() -> i64 {
    std::env::var("MUNCHRS_SYNC_INTERVAL_SECS")
        .ok()
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(DEFAULT_SYNC_INTERVAL_SECS)
        .max(0)
}

/// Result of running a git-aware auto-sync check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncOutcome {
    /// Skipped because the last check ran recently.
    Throttled,
    /// Skipped because the repository folder is not a git worktree.
    NotGit,
    /// Git state matches the index with no changed files.
    UpToDate,
    /// Incrementally updated the listed counts of upserted and deleted files.
    Synced {
        /// Number of new or modified files re-parsed.
        updated: usize,
        /// Number of deleted or skipped files removed from the index.
        deleted: usize,
    },
    /// Too many files changed for automatic sync; caller should advise
    /// `munchrs index`.
    TooManyChanges(usize),
}

/// Returns the current git `HEAD` commit hash for `repo_path`, if inside a git
/// worktree.
pub fn get_git_head(repo_path: &Path) -> Option<String> {
    Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(repo_path)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Resolves the top-level git worktree root containing `path`, if any.
pub fn find_git_root(path: &Path) -> Option<std::path::PathBuf> {
    Command::new("git")
        .args(["rev-parse", "--show-toplevel"])
        .current_dir(path)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| std::path::PathBuf::from(String::from_utf8_lossy(&o.stdout).trim()))
}

/// Checks git state for a repository and incrementally re-indexes changed files
/// when stale.
///
/// # Errors
///
/// Returns [`crate::error::Error::Storage`] if updating SQLite fails.
pub fn sync_if_stale(db: &mut RepoDb, force: bool) -> Result<SyncOutcome> {
    let meta = db.load_meta()?;
    let now = Utc::now().timestamp();

    let interval = sync_interval_secs();
    if !force && interval > 0 && now.saturating_sub(meta.last_sync_epoch) < interval {
        return Ok(SyncOutcome::Throttled);
    }

    let root = Path::new(&meta.folder_path);
    if !root.is_dir() {
        return Ok(SyncOutcome::NotGit);
    }

    let Some(current_head) = get_git_head(root) else {
        db.touch_sync_epoch(now, "")?;
        return Ok(SyncOutcome::NotGit);
    };

    let changed = collect_git_changed_paths(root, &meta.git_head, &current_head);
    if changed.is_empty() {
        db.touch_sync_epoch(now, &current_head)?;
        return Ok(SyncOutcome::UpToDate);
    }

    if !force && changed.len() > MAX_AUTO_SYNC_FILES {
        db.touch_sync_epoch(now, &meta.git_head)?;
        return Ok(SyncOutcome::TooManyChanges(changed.len()));
    }

    let existing_hashes = db.file_hashes()?;
    let mut upserts = Vec::new();
    let mut deleted = Vec::new();

    for rel in changed {
        let abs = root.join(&rel);
        if !abs.is_file() {
            if existing_hashes.contains_key(&rel) {
                deleted.push(rel);
            }
            continue;
        }
        if !validate_path(root, &abs) || is_secret_file(&rel) {
            if existing_hashes.contains_key(&rel) {
                deleted.push(rel);
            }
            continue;
        }
        let Some(lang_key) = language_for_path(&abs) else {
            continue;
        };
        if let Ok(file_meta) = fs::metadata(&abs)
            && file_meta.len() > DEFAULT_MAX_FILE_SIZE
        {
            continue;
        }
        if is_binary_file(&abs) {
            continue;
        }
        let Ok(content) = fs::read_to_string(&abs) else {
            continue;
        };
        let hash = file_hash(&content);
        if existing_hashes.get(&rel).map(String::as_str) == Some(hash.as_str()) {
            continue;
        }

        let mut parsed = parse_file(&content, &rel, lang_key);
        summarize_symbols(&mut parsed.symbols);
        let file_lang = parsed.symbols.first().map_or_else(
            || display_language(lang_key).to_string(),
            |s| s.language.clone(),
        );

        upserts.push(FilePayload {
            path: rel,
            language: file_lang,
            content_hash: hash,
            symbols: parsed.symbols,
            imports: parsed.imports,
            imports_text: parsed.imports_text,
            references: parsed.references,
        });
    }

    if upserts.is_empty() && deleted.is_empty() {
        db.touch_sync_epoch(now, &current_head)?;
        return Ok(SyncOutcome::UpToDate);
    }

    let updated_count = upserts.len();
    let deleted_count = deleted.len();
    db.apply_incremental(&upserts, &deleted, &current_head)?;
    Ok(SyncOutcome::Synced {
        updated: updated_count,
        deleted: deleted_count,
    })
}

fn collect_git_changed_paths(root: &Path, old_head: &str, current_head: &str) -> Vec<String> {
    let mut paths = BTreeSet::new();

    // 1. Committed changes between indexed HEAD and current HEAD (branch switch, pull, commit).
    if !old_head.is_empty()
        && old_head != current_head
        && let Ok(output) = Command::new("git")
            .args(["diff", "--name-only", old_head, current_head])
            .current_dir(root)
            .output()
        && output.status.success()
    {
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            let trimmed = line.trim();
            if !trimmed.is_empty() {
                paths.insert(trimmed.replace('\\', "/"));
            }
        }
    }

    // 2. Uncommitted working-tree and untracked changes.
    if let Ok(output) = Command::new("git")
        .args(["status", "--porcelain", "-uall"])
        .current_dir(root)
        .output()
        && output.status.success()
    {
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            if line.len() < 4 {
                continue;
            }
            let path_part = line[3..].trim();
            // Handle renames (`old -> new`) by queueing both paths.
            if let Some((from, to)) = path_part.split_once(" -> ") {
                paths.insert(unquote_git_path(from));
                paths.insert(unquote_git_path(to));
            } else if !path_part.is_empty() {
                paths.insert(unquote_git_path(path_part));
            }
        }
    }

    paths.into_iter().collect()
}

fn unquote_git_path(raw: &str) -> String {
    let trimmed = raw.trim();
    let unquoted = trimmed
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(trimmed);
    unquoted.replace('\\', "/")
}
