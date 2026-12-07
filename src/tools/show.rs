//! Symbol source retrieval (`show` with `--bundle`) and file line slicing (`slice`).

use crate::error::{Error, Result};
use crate::format::{OutputFormat, PlainSymbolView, format_plain_symbol, render_structured};
use crate::parser::symbols::compute_content_hash;
use crate::storage::{IndexStore, read_symbol_source, resolve_original_file};
use crate::tools::{SyncMode, open_repo};
use serde::Serialize;
use std::collections::HashMap;
use std::fs;
use std::path::Path;

/// Maximum context lines before or after a symbol.
const MAX_CONTEXT_LINES: usize = 50;

/// Options controlling `show_symbols` output.
#[derive(Debug, Clone, Copy, Default)]
pub struct ShowOptions {
    /// Number of surrounding lines before and after each symbol.
    pub context_lines: usize,
    /// Include the file's import/use header block alongside each symbol.
    pub bundle: bool,
    /// Verify the current source SHA-256 against the indexed content hash.
    pub verify: bool,
}

#[derive(Debug, Serialize)]
struct ShownSymbol {
    id: String,
    kind: String,
    name: String,
    file: String,
    line: usize,
    end_line: usize,
    signature: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    docstring: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    imports: Option<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    context_before: String,
    source: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    context_after: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    warning: Option<String>,
}

#[derive(Debug, Serialize)]
struct ShowResponse {
    repo: String,
    count: usize,
    symbols: Vec<ShownSymbol>,
}

#[derive(Debug, Serialize)]
struct SliceResponse {
    repo: String,
    file: String,
    start_line: usize,
    end_line: usize,
    total_lines: usize,
    content: String,
}

/// Fetches the exact source code of one or more symbols by ID, optionally
/// including file imports (`--bundle`), surrounding context lines, and drift
/// verification.
///
/// # Errors
///
/// Returns [`Error::SymbolNotFound`] if any requested symbol ID is missing, or
/// [`Error::InvalidInput`] if `symbol_ids` is empty.
pub fn show_symbols(
    repo_arg: Option<&str>,
    symbol_ids: &[String],
    options: ShowOptions,
    cwd: &Path,
    store: &IndexStore,
    format: OutputFormat,
) -> Result<String> {
    if symbol_ids.is_empty() {
        return Err(Error::InvalidInput(
            "at least one symbol id is required".to_string(),
        ));
    }

    let context_lines = options.context_lines.min(MAX_CONTEXT_LINES);
    let (meta, db) = open_repo(repo_arg, cwd, store, SyncMode::Auto)?;
    let root = Path::new(&meta.folder_path);

    let mut file_cache: HashMap<String, String> = HashMap::new();
    let mut import_cache: HashMap<String, String> = HashMap::new();
    let mut shown = Vec::with_capacity(symbol_ids.len());

    for symbol_id in symbol_ids {
        let sym = db
            .get_symbol(symbol_id)?
            .ok_or_else(|| Error::SymbolNotFound(symbol_id.clone()))?;
        let source = read_symbol_source(root, &sym)?;

        let warning = if options.verify && !sym.content_hash.is_empty() {
            let actual = compute_content_hash(source.as_bytes());
            if actual != sym.content_hash {
                Some("content hash mismatch (source changed since indexing)".to_string())
            } else {
                None
            }
        } else {
            None
        };

        let (context_before, context_after) = if context_lines > 0 {
            let all_text = if let Some(cached) = file_cache.get(&sym.file) {
                cached.as_str()
            } else {
                let path = resolve_original_file(root, &sym.file)?;
                let text = fs::read_to_string(&path)?;
                file_cache.insert(sym.file.clone(), text);
                file_cache.get(&sym.file).map(String::as_str).unwrap_or("")
            };
            extract_context_lines(all_text, sym.line, sym.end_line, context_lines)
        } else {
            (String::new(), String::new())
        };

        let imports = if options.bundle {
            let text = if let Some(cached) = import_cache.get(&sym.file) {
                cached.clone()
            } else {
                let fetched = db.file_imports_text(&sym.file)?;
                import_cache.insert(sym.file.clone(), fetched.clone());
                fetched
            };
            Some(text)
        } else {
            None
        };

        shown.push(ShownSymbol {
            id: sym.id,
            kind: sym.kind,
            name: sym.name,
            file: sym.file,
            line: sym.line,
            end_line: sym.end_line,
            signature: sym.signature,
            docstring: sym.docstring,
            imports,
            context_before,
            source,
            context_after,
            warning,
        });
    }

    let resp = ShowResponse {
        repo: meta.repo_id,
        count: shown.len(),
        symbols: shown,
    };

    render_structured(&resp, format, || {
        resp.symbols
            .iter()
            .map(|s| {
                format_plain_symbol(&PlainSymbolView {
                    id: &s.id,
                    kind: &s.kind,
                    file: &s.file,
                    line: s.line,
                    end_line: s.end_line,
                    signature: &s.signature,
                    docstring: &s.docstring,
                    imports: s.imports.as_deref(),
                    context_before: &s.context_before,
                    source: &s.source,
                    context_after: &s.context_after,
                    warning: s.warning.as_deref(),
                })
            })
            .collect::<Vec<_>>()
            .join("\n\n---\n\n")
    })
}

/// Reads an inclusive 1-indexed line range (`START:END`) from a repository
/// file.
///
/// # Errors
///
/// Returns [`Error::InvalidInput`] for malformed ranges or
/// [`Error::InvalidPath`] if the file does not exist inside the repository.
pub fn slice_file(
    repo_arg: Option<&str>,
    file_path: &str,
    range_spec: &str,
    cwd: &Path,
    store: &IndexStore,
    format: OutputFormat,
) -> Result<String> {
    let (start_line, end_line) = parse_line_range(range_spec)?;
    let (meta, _db) = open_repo(repo_arg, cwd, store, SyncMode::Off)?;
    let root = Path::new(&meta.folder_path);
    let normalized = file_path.trim().trim_start_matches("./");
    let full_path = resolve_original_file(root, normalized)?;
    let text = fs::read_to_string(&full_path)?;

    let all_lines: Vec<&str> = text.lines().collect();
    let total_lines = all_lines.len();
    if total_lines == 0 {
        let resp = SliceResponse {
            repo: meta.repo_id,
            file: normalized.to_string(),
            start_line: 0,
            end_line: 0,
            total_lines: 0,
            content: String::new(),
        };
        return render_structured(&resp, format, || format!("file: {} (empty)", resp.file));
    }

    let clamped_start = start_line.min(total_lines);
    let clamped_end = end_line.min(total_lines).max(clamped_start);
    let content = all_lines[clamped_start - 1..clamped_end].join("\n");

    let resp = SliceResponse {
        repo: meta.repo_id,
        file: normalized.to_string(),
        start_line: clamped_start,
        end_line: clamped_end,
        total_lines,
        content,
    };

    render_structured(&resp, format, || {
        let numbered = resp
            .content
            .lines()
            .enumerate()
            .map(|(offset, line)| format!("{:>4} | {line}", resp.start_line + offset))
            .collect::<Vec<_>>()
            .join("\n");
        format!(
            "file: {}:{}-{} (of {})\n\n{numbered}",
            resp.file, resp.start_line, resp.end_line, resp.total_lines
        )
    })
}

fn parse_line_range(spec: &str) -> Result<(usize, usize)> {
    let trimmed = spec.trim();
    let (start_str, end_str) = trimmed
        .split_once(':')
        .or_else(|| trimmed.split_once('-'))
        .ok_or_else(|| {
            Error::InvalidInput(format!("expected line range `START:END`, got `{spec}`"))
        })?;
    let start: usize = start_str
        .trim()
        .parse()
        .map_err(|_| Error::InvalidInput(format!("invalid start line in `{spec}`")))?;
    let end: usize = end_str
        .trim()
        .parse()
        .map_err(|_| Error::InvalidInput(format!("invalid end line in `{spec}`")))?;
    if start == 0 || end < start {
        return Err(Error::InvalidInput(format!(
            "line range must be 1-indexed with start <= end, got `{spec}`"
        )));
    }
    Ok((start, end))
}

fn extract_context_lines(
    all_text: &str,
    start_line: usize,
    end_line: usize,
    context_lines: usize,
) -> (String, String) {
    let lines: Vec<&str> = all_text.split('\n').collect();
    let start_idx = start_line.saturating_sub(1).min(lines.len());
    let end_idx = end_line.min(lines.len());
    let before_start = start_idx.saturating_sub(context_lines);
    let after_end = end_idx.saturating_add(context_lines).min(lines.len());

    let before = if before_start < start_idx {
        lines[before_start..start_idx].join("\n")
    } else {
        String::new()
    };
    let after = if end_idx < after_end {
        lines[end_idx..after_end].join("\n")
    } else {
        String::new()
    };
    (before, after)
}
