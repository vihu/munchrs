//! High-level repository operations backing `munchrs` CLI commands.

pub mod graph;
pub mod index_folder;
pub mod outline;
pub mod repos;
pub mod search;
pub mod show;
pub mod tree;

use crate::error::{Error, Result};
use crate::storage::{IndexStore, RepoDb, RepoMeta, SyncOutcome, find_git_root, sync_if_stale};
use std::path::Path;

/// Resolves and opens an indexed repository from an explicit `-r/--repo`
/// identifier or by matching the current working directory.
///
/// When `sync_mode` is [`SyncMode::Auto`], checks git state (throttled) and
/// incrementally refreshes up to 50 changed files before returning.
///
/// # Errors
///
/// Returns [`Error::RepoNotFound`], [`Error::NotIndexed`], or
/// [`Error::InvalidInput`] if no unambiguous indexed repository matches.
pub fn open_repo(
    repo_arg: Option<&str>,
    cwd: &Path,
    store: &IndexStore,
    sync_mode: SyncMode,
) -> Result<(RepoMeta, RepoDb)> {
    let repo_id = resolve_repo_id(repo_arg, cwd, store)?;
    let mut db = store.open(&repo_id)?;

    if sync_mode == SyncMode::Auto {
        match sync_if_stale(&mut db, false)? {
            SyncOutcome::TooManyChanges(count) => {
                eprintln!(
                    "munchrs: {count} files changed since last index; run `munchrs index` to refresh"
                );
            }
            SyncOutcome::Synced { .. }
            | SyncOutcome::Throttled
            | SyncOutcome::NotGit
            | SyncOutcome::UpToDate => {}
        }
    }

    let meta = db.load_meta()?;
    Ok((meta, db))
}

/// Controls whether read queries run git-aware auto-sync before reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncMode {
    /// Automatically re-index changed git files when stale.
    Auto,
    /// Skip git staleness checks.
    Off,
}

/// Resolves an explicit repo selector or current working directory to a stored
/// `repo_id`.
///
/// # Errors
///
/// Returns [`Error::RepoNotFound`], [`Error::NotIndexed`], or
/// [`Error::InvalidInput`] if resolution fails or is ambiguous.
pub fn resolve_repo_id(repo_arg: Option<&str>, cwd: &Path, store: &IndexStore) -> Result<String> {
    let repos = store.list_repos()?;

    if let Some(raw) = repo_arg {
        let query = raw.trim();
        // 1. Exact repo_id match.
        if let Some(found) = repos.iter().find(|r| r.repo_id == query) {
            return Ok(found.repo_id.clone());
        }

        // 2. Strip legacy `local/` prefix if supplied.
        let stripped = query.strip_prefix("local/").unwrap_or(query);

        // 3. Match by directory name (must be unambiguous).
        let by_name: Vec<&RepoMeta> = repos.iter().filter(|r| r.name == stripped).collect();
        if by_name.len() == 1 {
            return Ok(by_name[0].repo_id.clone());
        }
        if by_name.len() > 1 {
            let choices: Vec<&str> = by_name.iter().map(|r| r.repo_id.as_str()).collect();
            return Err(Error::InvalidInput(format!(
                "ambiguous repo name `{query}`; matches: {}",
                choices.join(", ")
            )));
        }

        // 4. Match by filesystem path if `query` points to a directory.
        let candidate = Path::new(query);
        if candidate.is_dir()
            && let Ok(canon) = candidate.canonicalize()
        {
            let expected_id = IndexStore::repo_id_for_path(&canon);
            if repos.iter().any(|r| r.repo_id == expected_id) {
                return Ok(expected_id);
            }
            return Err(Error::NotIndexed(format!(
                "{} (run `munchrs index {}`)",
                canon.display(),
                query
            )));
        }

        return Err(Error::RepoNotFound(query.to_string()));
    }

    // CWD-first resolution: match canonical CWD or any ancestor / git root.
    let canon_cwd = cwd.canonicalize().unwrap_or_else(|_| cwd.to_path_buf());
    let mut best: Option<&RepoMeta> = None;
    for repo in &repos {
        let root = Path::new(&repo.folder_path);
        if canon_cwd.starts_with(root) {
            match best {
                Some(prev) if prev.folder_path.len() >= repo.folder_path.len() => {}
                _ => best = Some(repo),
            }
        }
    }
    if let Some(matched) = best {
        return Ok(matched.repo_id.clone());
    }

    let target_hint = find_git_root(&canon_cwd).unwrap_or(canon_cwd);
    let legacy_note = if store.has_legacy_json_indexes() {
        " (legacy JSON indexes found; SQLite format requires re-indexing)"
    } else {
        ""
    };
    Err(Error::NotIndexed(format!(
        "{}{legacy_note}; run `munchrs index`",
        target_hint.display()
    )))
}
