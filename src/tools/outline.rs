//! Repository-level overview and single/multi-file symbol outline commands.

use crate::error::Result;
use crate::format::{OutputFormat, format_symbol_nodes, render_structured};
use crate::parser::{Symbol, build_symbol_tree};
use crate::storage::IndexStore;
use crate::tools::{SyncMode, open_repo};
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Serialize)]
struct CountRow {
    name: String,
    count: usize,
}

#[derive(Debug, Serialize)]
struct RepoOutlineResponse {
    repo: String,
    folder_path: String,
    indexed_at: String,
    files: usize,
    symbols: usize,
    languages: Vec<CountRow>,
    kinds: Vec<CountRow>,
    directories: Vec<CountRow>,
}

#[derive(Debug, Serialize)]
struct OutlineSymbolRow {
    id: String,
    kind: String,
    name: String,
    line: usize,
    end_line: usize,
    signature: String,
    parent: String,
}

#[derive(Debug, Serialize)]
struct FileOutlineResponse {
    repo: String,
    file: String,
    language: String,
    symbols: Vec<OutlineSymbolRow>,
}

#[derive(Debug, Serialize)]
struct FileOutlineSection {
    file: String,
    language: String,
    symbols: Vec<OutlineSymbolRow>,
}

#[derive(Debug, Serialize)]
struct MultiFileOutlineResponse {
    repo: String,
    count: usize,
    files: Vec<FileOutlineSection>,
}

/// Returns a high-level overview of the repository: file counts, languages,
/// symbol kinds, and top-level directories.
///
/// # Errors
///
/// Returns an error if the repository is not indexed or SQLite queries fail.
pub fn get_repo_outline(
    repo_arg: Option<&str>,
    cwd: &Path,
    store: &IndexStore,
    format: OutputFormat,
) -> Result<String> {
    let (meta, db) = open_repo(repo_arg, cwd, store, SyncMode::Auto)?;
    let files = db.list_files("")?;
    let kind_counts = db.symbol_kind_counts()?;

    let mut dir_counts: BTreeMap<String, usize> = BTreeMap::new();
    for f in &files {
        let dir = match f.path.find('/') {
            Some(pos) => format!("{}/", &f.path[..pos]),
            None => "(root)".to_string(),
        };
        *dir_counts.entry(dir).or_insert(0) += 1;
    }

    let mut directories: Vec<CountRow> = dir_counts
        .into_iter()
        .map(|(name, count)| CountRow { name, count })
        .collect();
    directories.sort_by_key(|row| std::cmp::Reverse(row.count));

    let mut kinds: Vec<CountRow> = kind_counts
        .into_iter()
        .map(|(name, count)| CountRow { name, count })
        .collect();
    kinds.sort_by_key(|row| std::cmp::Reverse(row.count));

    let mut languages: Vec<CountRow> = meta
        .languages
        .into_iter()
        .map(|(name, count)| CountRow { name, count })
        .collect();
    languages.sort_by_key(|row| std::cmp::Reverse(row.count));

    let resp = RepoOutlineResponse {
        repo: meta.repo_id,
        folder_path: meta.folder_path,
        indexed_at: meta.indexed_at,
        files: meta.file_count,
        symbols: meta.symbol_count,
        languages,
        kinds,
        directories,
    };

    render_structured(&resp, format, || {
        let langs = resp
            .languages
            .iter()
            .map(|r| format!("{}={}", r.name, r.count))
            .collect::<Vec<_>>()
            .join(", ");
        let kinds_str = resp
            .kinds
            .iter()
            .map(|r| format!("{}={}", r.name, r.count))
            .collect::<Vec<_>>()
            .join(", ");
        let dirs = resp
            .directories
            .iter()
            .map(|r| format!("{}={}", r.name, r.count))
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "repo: {} | indexed: {}\nfiles: {} | symbols: {}\nlanguages: {langs}\nkinds: {kinds_str}\ndirectories: {dirs}",
            resp.repo, resp.indexed_at, resp.files, resp.symbols
        )
    })
}

/// Returns all symbols in `file_path` with signatures and line ranges.
///
/// # Errors
///
/// Returns an error if the repository is not indexed or SQLite queries fail.
pub fn get_file_outline(
    repo_arg: Option<&str>,
    file_path: &str,
    cwd: &Path,
    store: &IndexStore,
    format: OutputFormat,
) -> Result<String> {
    let (meta, db) = open_repo(repo_arg, cwd, store, SyncMode::Auto)?;
    let normalized = file_path.trim().trim_start_matches("./");
    let symbols = db.symbols_in_file(normalized)?;
    let language = symbols
        .first()
        .map(|s| s.language.clone())
        .unwrap_or_default();

    let resp = FileOutlineResponse {
        repo: meta.repo_id,
        file: normalized.to_string(),
        language,
        symbols: to_outline_rows(&symbols),
    };

    render_structured(&resp, format, || {
        format_plain_file_section(&resp.repo, &resp.file, &resp.language, &symbols)
    })
}

/// Returns symbol outlines for multiple files in a single SQLite session.
///
/// # Errors
///
/// Returns an error if the repository is not indexed or SQLite queries fail.
pub fn get_files_outline(
    repo_arg: Option<&str>,
    file_paths: &[String],
    cwd: &Path,
    store: &IndexStore,
    format: OutputFormat,
) -> Result<String> {
    if file_paths.len() == 1 {
        return get_file_outline(repo_arg, &file_paths[0], cwd, store, format);
    }

    let (meta, db) = open_repo(repo_arg, cwd, store, SyncMode::Auto)?;
    let mut sections = Vec::with_capacity(file_paths.len());
    let mut raw_symbols: Vec<(String, String, Vec<Symbol>)> = Vec::with_capacity(file_paths.len());

    for file_path in file_paths {
        let normalized = file_path.trim().trim_start_matches("./");
        let symbols = db.symbols_in_file(normalized)?;
        let language = symbols
            .first()
            .map(|s| s.language.clone())
            .unwrap_or_default();
        sections.push(FileOutlineSection {
            file: normalized.to_string(),
            language: language.clone(),
            symbols: to_outline_rows(&symbols),
        });
        raw_symbols.push((normalized.to_string(), language, symbols));
    }

    let resp = MultiFileOutlineResponse {
        repo: meta.repo_id,
        count: sections.len(),
        files: sections,
    };

    render_structured(&resp, format, || {
        raw_symbols
            .iter()
            .map(|(file, lang, syms)| format_plain_file_section(&resp.repo, file, lang, syms))
            .collect::<Vec<_>>()
            .join("\n\n---\n\n")
    })
}

fn to_outline_rows(symbols: &[Symbol]) -> Vec<OutlineSymbolRow> {
    symbols
        .iter()
        .map(|s| OutlineSymbolRow {
            id: s.id.clone(),
            kind: s.kind.clone(),
            name: s.name.clone(),
            line: s.line,
            end_line: s.end_line,
            signature: s.signature.clone(),
            parent: s.parent.clone().unwrap_or_default(),
        })
        .collect()
}

fn format_plain_file_section(repo: &str, file: &str, language: &str, symbols: &[Symbol]) -> String {
    if symbols.is_empty() {
        return format!("repo: {repo} | file: {file}\n\n(no symbols)");
    }
    let tree = build_symbol_tree(symbols);
    format!(
        "repo: {repo} | file: {file} | language: {language}\n\n{}",
        format_symbol_nodes(&tree, 0).trim_end()
    )
}
