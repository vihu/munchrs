//! Structural import, reference, and caller graph queries.

use crate::error::Result;
use crate::format::{OutputFormat, render_structured};
use crate::storage::{ImporterMatch, IndexStore, ReferenceFileSummary, ReferenceMatch};
use crate::tools::{SyncMode, open_repo};
use serde::Serialize;
use std::path::Path;

/// Controls whether `refs`/`callers` returns detailed rows or a per-file
/// summary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReferenceView {
    /// One row per matching occurrence.
    Detailed,
    /// Grouped counts, lines, and callers per file.
    Summary,
}

/// Controls whether to return all references or only call sites.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReferenceScope {
    /// All AST references and call sites.
    All,
    /// Only call sites invoking the symbol.
    Calls,
}

/// Query options for `find_references`.
#[derive(Debug, Clone, Copy)]
pub struct ReferenceOptions {
    /// Reference scope (all references vs call sites only).
    pub scope: ReferenceScope,
    /// Output granularity (detailed rows vs per-file summary).
    pub view: ReferenceView,
    /// Maximum number of matches (or files in summary mode) to return.
    pub max_results: usize,
}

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
    returned: usize,
    total: usize,
    references: Vec<ReferenceMatch>,
}

#[derive(Debug, Serialize)]
struct ReferencesSummaryResponse {
    repo: String,
    symbol: String,
    mode: String,
    total_refs: usize,
    total_files: usize,
    files: Vec<ReferenceFileSummary>,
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
    let max_results = max_results.clamp(1, 500);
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

/// Finds references or call sites for a symbol name or symbol ID.
///
/// # Errors
///
/// Returns an error if the repository is not indexed or SQLite queries fail.
pub fn find_references(
    repo_arg: Option<&str>,
    symbol: &str,
    options: ReferenceOptions,
    cwd: &Path,
    store: &IndexStore,
    format: OutputFormat,
) -> Result<String> {
    let only_calls = options.scope == ReferenceScope::Calls;
    let max_results = options.max_results.clamp(1, 500);
    let (meta, db) = open_repo(repo_arg, cwd, store, SyncMode::Auto)?;
    let mode = if only_calls { "callers" } else { "refs" };

    if options.view == ReferenceView::Summary {
        let (files, total_refs, total_files) =
            db.summarize_references(symbol, only_calls, max_results)?;
        let resp = ReferencesSummaryResponse {
            repo: meta.repo_id,
            symbol: symbol.to_string(),
            mode: mode.to_string(),
            total_refs,
            total_files,
            files,
        };
        return render_structured(&resp, format, || {
            let mut lines = vec![format!(
                "repo: {} | symbol: {} | {mode}: {} in {} files",
                resp.repo, resp.symbol, resp.total_refs, resp.total_files
            )];
            for f in &resp.files {
                lines.push(format!(
                    "- {} ({}x, lines: {}) [{}]",
                    f.file, f.count, f.lines, f.callers
                ));
            }
            lines.join("\n")
        });
    }

    let (references, total) = db.find_references(symbol, only_calls, max_results)?;
    let resp = ReferencesResponse {
        repo: meta.repo_id,
        symbol: symbol.to_string(),
        mode: mode.to_string(),
        returned: references.len(),
        total,
        references,
    };

    render_structured(&resp, format, || {
        let mut lines = vec![format!(
            "repo: {} | symbol: {} | {mode}: {}/{}",
            resp.repo, resp.symbol, resp.returned, resp.total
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
