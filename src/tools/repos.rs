//! Listing and dropping indexed repositories.

use crate::error::{Error, Result};
use crate::format::{OutputFormat, render_structured};
use crate::storage::IndexStore;
use crate::tools::resolve_repo_id;
use serde::Serialize;
use std::path::Path;

#[derive(Debug, Serialize)]
struct RepoRow {
    repo: String,
    name: String,
    folder_path: String,
    files: usize,
    symbols: usize,
    languages: String,
    indexed_at: String,
}

#[derive(Debug, Serialize)]
struct ReposResponse {
    count: usize,
    repos: Vec<RepoRow>,
}

#[derive(Debug, Serialize)]
struct DropResponse {
    repo: String,
    deleted: bool,
}

/// Lists all indexed repositories stored under `~/.munchrs/repos/`.
///
/// # Errors
///
/// Returns an error if the store cannot be read or output encoding fails.
pub fn list_repos(store: &IndexStore, format: OutputFormat) -> Result<String> {
    let metas = store.list_repos()?;
    let rows: Vec<RepoRow> = metas
        .into_iter()
        .map(|m| {
            let languages = m
                .languages
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join(" ");
            RepoRow {
                repo: m.repo_id,
                name: m.name,
                folder_path: m.folder_path,
                files: m.file_count,
                symbols: m.symbol_count,
                languages,
                indexed_at: m.indexed_at,
            }
        })
        .collect();

    let resp = ReposResponse {
        count: rows.len(),
        repos: rows,
    };

    render_structured(&resp, format, || {
        if resp.repos.is_empty() {
            return "No indexed repositories found.".to_string();
        }
        let mut lines = vec![format!("{} indexed repositories", resp.count)];
        for r in &resp.repos {
            lines.push(format!(
                "- {} ({} files, {} symbols) [{}] {}",
                r.repo, r.files, r.symbols, r.languages, r.folder_path
            ));
        }
        lines.join("\n")
    })
}

/// Deletes the SQLite index for a repository resolved by name/ID or CWD.
///
/// # Errors
///
/// Returns [`Error::RepoNotFound`] or [`Error::NotIndexed`] if no index exists.
pub fn drop_repo(
    repo_arg: Option<&str>,
    cwd: &Path,
    store: &IndexStore,
    format: OutputFormat,
) -> Result<String> {
    let repo_id = resolve_repo_id(repo_arg, cwd, store)?;
    let deleted = store.delete_repo(&repo_id)?;
    if !deleted {
        return Err(Error::NotIndexed(repo_id));
    }

    let resp = DropResponse {
        repo: repo_id,
        deleted,
    };
    render_structured(&resp, format, || format!("Index deleted for {}", resp.repo))
}
