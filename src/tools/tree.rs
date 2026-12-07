//! File tree command for indexed repositories.

use crate::error::Result;
use crate::format::{OutputFormat, TreeFileEntry, format_plain_file_tree, render_structured};
use crate::storage::IndexStore;
use crate::tools::{SyncMode, open_repo};
use serde::Serialize;
use std::path::Path;

#[derive(Debug, Serialize)]
struct FileTreeRow {
    path: String,
    language: String,
    symbols: usize,
}

#[derive(Debug, Serialize)]
struct FileTreeResponse {
    repo: String,
    prefix: String,
    count: usize,
    files: Vec<FileTreeRow>,
}

/// Lists indexed files under an optional `path_prefix`.
///
/// # Errors
///
/// Returns an error if the repository is not indexed or SQLite queries fail.
pub fn get_file_tree(
    repo_arg: Option<&str>,
    path_prefix: &str,
    cwd: &Path,
    store: &IndexStore,
    format: OutputFormat,
) -> Result<String> {
    let (meta, db) = open_repo(repo_arg, cwd, store, SyncMode::Auto)?;
    let prefix = path_prefix.trim().trim_start_matches("./");
    let indexed = db.list_files(prefix)?;

    let rows: Vec<FileTreeRow> = indexed
        .iter()
        .map(|f| FileTreeRow {
            path: f.path.clone(),
            language: f.language.clone(),
            symbols: f.symbol_count,
        })
        .collect();

    let resp = FileTreeResponse {
        repo: meta.repo_id,
        prefix: prefix.to_string(),
        count: rows.len(),
        files: rows,
    };

    render_structured(&resp, format, || {
        if indexed.is_empty() {
            return format!("repo: {} | files: 0\n\n(no files)", resp.repo);
        }
        let entries: Vec<TreeFileEntry> = indexed
            .iter()
            .map(|f| TreeFileEntry {
                path: f.path.clone(),
                language: f.language.clone(),
                symbol_count: f.symbol_count,
            })
            .collect();
        format!(
            "repo: {} | files: {}\n\n{}",
            resp.repo,
            resp.count,
            format_plain_file_tree(&entries, prefix).trim_end()
        )
    })
}
