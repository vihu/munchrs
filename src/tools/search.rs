//! Symbol search (FTS5/BM25) and full-text grep across indexed files.

use crate::error::Result;
use crate::format::{OutputFormat, render_structured};
use crate::storage::{IndexStore, ScoredSymbol, match_glob_pattern, resolve_original_file};
use crate::summarizer::truncate_chars;
use crate::tools::{SyncMode, open_repo};
use serde::Serialize;
use std::fs;
use std::path::Path;

/// Maximum length of a matched text line in `grep` output.
const MAX_GREP_LINE_CHARS: usize = 200;

/// Filter options for `find_symbols`.
#[derive(Debug, Clone, Default)]
pub struct FindOptions<'a> {
    /// Optional symbol kind filter (`function`, `method`, `class`, `type`,
    /// `constant`).
    pub kind: Option<&'a str>,
    /// Optional language filter (for example `rust` or `typescript`).
    pub language: Option<&'a str>,
    /// Optional file glob filter (for example `src/**/*.rs`).
    pub file_pattern: Option<&'a str>,
    /// Maximum number of results to return (clamped to `1..=100`).
    pub max_results: usize,
}

#[derive(Debug, Serialize)]
struct FindResponse {
    repo: String,
    query: String,
    returned: usize,
    total: usize,
    results: Vec<ScoredSymbol>,
}

#[derive(Debug, Serialize)]
struct GrepRow {
    file: String,
    line: usize,
    text: String,
}

#[derive(Debug, Serialize)]
struct GrepResponse {
    repo: String,
    query: String,
    returned: usize,
    truncated: bool,
    matches: Vec<GrepRow>,
}

/// Searches indexed symbols using SQLite FTS5 BM25 ranking plus exact-name
/// boosts.
///
/// # Errors
///
/// Returns an error if the repository is not indexed or SQLite queries fail.
pub fn find_symbols(
    repo_arg: Option<&str>,
    query: &str,
    options: &FindOptions<'_>,
    cwd: &Path,
    store: &IndexStore,
    format: OutputFormat,
) -> Result<String> {
    let max_results = options.max_results.clamp(1, 100);
    let (meta, db) = open_repo(repo_arg, cwd, store, SyncMode::Auto)?;
    let (results, total) = db.search_symbols(
        query,
        options.kind,
        options.language,
        options.file_pattern,
        max_results,
    )?;

    let resp = FindResponse {
        repo: meta.repo_id,
        query: query.to_string(),
        returned: results.len(),
        total,
        results,
    };

    render_structured(&resp, format, || {
        let mut lines = vec![format!(
            "repo: {} | query: {} | results: {}/{}",
            resp.repo, resp.query, resp.returned, resp.total
        )];
        for hit in &resp.results {
            lines.push(format!(
                "- [{}] {}:{} {} ({}) [score={}]",
                hit.kind, hit.file, hit.line, hit.signature, hit.id, hit.score
            ));
        }
        lines.join("\n")
    })
}

/// Case-insensitive substring search across indexed source files on disk.
///
/// # Errors
///
/// Returns an error if the repository is not indexed or SQLite queries fail.
pub fn grep_text(
    repo_arg: Option<&str>,
    query: &str,
    file_pattern: Option<&str>,
    max_results: usize,
    cwd: &Path,
    store: &IndexStore,
    format: OutputFormat,
) -> Result<String> {
    let max_results = max_results.clamp(1, 100);
    let (meta, db) = open_repo(repo_arg, cwd, store, SyncMode::Auto)?;
    let root = Path::new(&meta.folder_path);
    let indexed_files = db.list_files("")?;

    let query_lower = query.to_lowercase();
    let mut matches = Vec::new();
    let mut truncated = false;

    'outer: for file in &indexed_files {
        if let Some(fp) = file_pattern
            && !match_glob_pattern(&file.path, fp)
        {
            continue;
        }
        let Ok(full_path) = resolve_original_file(root, &file.path) else {
            continue;
        };
        let Ok(content) = fs::read_to_string(&full_path) else {
            continue;
        };

        for (idx, line) in content.lines().enumerate() {
            if line.to_lowercase().contains(&query_lower) {
                matches.push(GrepRow {
                    file: file.path.clone(),
                    line: idx + 1,
                    text: truncate_chars(line.trim_end(), MAX_GREP_LINE_CHARS),
                });
                if matches.len() >= max_results {
                    truncated = true;
                    break 'outer;
                }
            }
        }
    }

    let resp = GrepResponse {
        repo: meta.repo_id,
        query: query.to_string(),
        returned: matches.len(),
        truncated,
        matches,
    };

    render_structured(&resp, format, || {
        let suffix = if resp.truncated { " (truncated)" } else { "" };
        let mut lines = vec![format!(
            "repo: {} | query: {} | matches: {}{suffix}",
            resp.repo, resp.query, resp.returned
        )];
        for m in &resp.matches {
            lines.push(format!("{}:{}: {}", m.file, m.line, m.text));
        }
        lines.join("\n")
    })
}
