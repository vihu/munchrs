//! Structural import, reference, and caller graph queries.

use crate::error::Result;
use crate::format::{OutputFormat, render_structured};
use crate::storage::{ImporterMatch, IndexStore, ReferenceMatch};
use crate::tools::{SyncMode, open_repo};
use serde::Serialize;
use std::path::Path;

#[derive(Debug, Serialize)]
struct ImportersResponse {
    repo: String,
    target: String,
    count: usize,
    importers: Vec<ImporterMatch>,
}

#[derive(Debug, Serialize)]
struct ReferencesResponse {
    repo: String,
    symbol: String,
    mode: String,
    count: usize,
    references: Vec<ReferenceMatch>,
}

/// Finds files in the repository that import `target_file` or module path.
///
/// # Errors
///
/// Returns an error if the repository is not indexed or SQLite queries fail.
pub fn find_importers(
    repo_arg: Option<&str>,
    target_file: &str,
    max_results: usize,
    cwd: &Path,
    store: &IndexStore,
    format: OutputFormat,
) -> Result<String> {
    let max_results = max_results.clamp(1, 200);
    let (meta, db) = open_repo(repo_arg, cwd, store, SyncMode::Auto)?;
    let importers = db.find_importers(target_file, max_results)?;

    let resp = ImportersResponse {
        repo: meta.repo_id,
        target: target_file.to_string(),
        count: importers.len(),
        importers,
    };

    render_structured(&resp, format, || {
        let mut lines = vec![format!(
            "repo: {} | target: {} | importers: {}",
            resp.repo, resp.target, resp.count
        )];
        for item in &resp.importers {
            lines.push(format!(
                "- {}:{} {} [{}]",
                item.file, item.line, item.raw, item.target
            ));
        }
        lines.join("\n")
    })
}

/// Finds all references (`only_calls = false`) or call sites (`only_calls = true`)
/// for a symbol name or symbol ID.
///
/// # Errors
///
/// Returns an error if the repository is not indexed or SQLite queries fail.
pub fn find_references(
    repo_arg: Option<&str>,
    symbol: &str,
    only_calls: bool,
    max_results: usize,
    cwd: &Path,
    store: &IndexStore,
    format: OutputFormat,
) -> Result<String> {
    let max_results = max_results.clamp(1, 200);
    let (meta, db) = open_repo(repo_arg, cwd, store, SyncMode::Auto)?;
    let references = db.find_references(symbol, only_calls, max_results)?;

    let mode = if only_calls { "callers" } else { "refs" };
    let resp = ReferencesResponse {
        repo: meta.repo_id,
        symbol: symbol.to_string(),
        mode: mode.to_string(),
        count: references.len(),
        references,
    };

    render_structured(&resp, format, || {
        let mut lines = vec![format!(
            "repo: {} | symbol: {} | {mode}: {}",
            resp.repo, resp.symbol, resp.count
        )];
        for r in &resp.references {
            let caller = if r.caller.is_empty() {
                "(top-level)"
            } else {
                r.caller.as_str()
            };
            lines.push(format!("- [{}] {}:{} in {caller}", r.kind, r.file, r.line));
        }
        lines.join("\n")
    })
}
