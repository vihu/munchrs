//! Output formatting for TOON v4.4, JSON, and plain text.

use crate::error::Result;
use crate::parser::SymbolNode;
use clap::ValueEnum;
use serde::Serialize;
use std::collections::BTreeMap;
use std::fmt::Write;
use toon_format::{Delimiter, EncodeOptions};

/// Supported CLI output serialization formats.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ValueEnum)]
pub enum OutputFormat {
    /// Spec-compliant TOON v4.4 using pipe delimiters.
    #[default]
    Toon,
    /// Pretty-printed JSON.
    Json,
    /// Human-readable plain text.
    Plain,
}

/// Encodes any serializable value as spec-compliant TOON v4.4 with pipe
/// delimiters.
///
/// # Errors
///
/// Returns [`crate::error::Error::Toon`] if encoding fails.
pub fn encode_toon<T: Serialize>(value: &T) -> Result<String> {
    let options = EncodeOptions::new().with_delimiter(Delimiter::Pipe);
    Ok(toon_format::encode(value, &options)?)
}

/// Encodes any serializable value as pretty-printed JSON.
///
/// # Errors
///
/// Returns [`crate::error::Error::Json`] if serialization fails.
pub fn encode_json<T: Serialize>(value: &T) -> Result<String> {
    Ok(serde_json::to_string_pretty(value)?)
}

/// Renders `value` according to `format`, falling back to `plain` for
/// [`OutputFormat::Plain`].
///
/// # Errors
///
/// Returns an encoding error if TOON or JSON serialization fails.
pub fn render_structured<T: Serialize>(
    value: &T,
    format: OutputFormat,
    plain: impl FnOnce() -> String,
) -> Result<String> {
    match format {
        OutputFormat::Toon => encode_toon(value),
        OutputFormat::Json => encode_json(value),
        OutputFormat::Plain => Ok(plain()),
    }
}

/// Renders a hierarchical file outline as plain indented lines.
pub fn format_symbol_nodes(nodes: &[SymbolNode], depth: usize) -> String {
    let mut out = String::new();
    let indent = "  ".repeat(depth);
    for node in nodes {
        let sym = &node.symbol;
        let _ = writeln!(
            out,
            "{indent}L{}  [{}]  {}  ({})",
            sym.line, sym.kind, sym.signature, sym.id
        );
        if !node.children.is_empty() {
            out.push_str(&format_symbol_nodes(&node.children, depth + 1));
        }
    }
    out
}

/// Entry describing an indexed file for plain tree rendering.
#[derive(Debug, Clone)]
pub struct TreeFileEntry {
    /// Relative path inside the repository (forward-slash separated).
    pub path: String,
    /// Source language label.
    pub language: String,
    /// Number of extracted symbols in this file.
    pub symbol_count: usize,
}

#[derive(Default)]
struct DirNode {
    dirs: BTreeMap<String, DirNode>,
    files: BTreeMap<String, (String, usize)>,
}

/// Renders a list of relative file entries as an indented directory tree.
pub fn format_plain_file_tree(files: &[TreeFileEntry], prefix: &str) -> String {
    let mut root = DirNode::default();
    for entry in files {
        let rel = entry
            .path
            .strip_prefix(prefix)
            .unwrap_or(&entry.path)
            .trim_start_matches('/');
        let parts: Vec<&str> = rel.split('/').filter(|p| !p.is_empty()).collect();
        if parts.is_empty() {
            continue;
        }
        let mut node = &mut root;
        for dir in &parts[..parts.len() - 1] {
            node = node.dirs.entry((*dir).to_string()).or_default();
        }
        let file_name = parts[parts.len() - 1].to_string();
        node.files
            .insert(file_name, (entry.language.clone(), entry.symbol_count));
    }

    let mut out = String::new();
    render_dir_node(&root, 0, &mut out);
    out
}

fn render_dir_node(node: &DirNode, depth: usize, out: &mut String) {
    let indent = "  ".repeat(depth);
    for (dir_name, child) in &node.dirs {
        let _ = writeln!(out, "{indent}{dir_name}/");
        render_dir_node(child, depth + 1, out);
    }
    for (file_name, (lang, sym_count)) in &node.files {
        if lang.is_empty() {
            let _ = writeln!(out, "{indent}{file_name}");
        } else {
            let _ = writeln!(out, "{indent}{file_name} [{lang}, {sym_count} symbols]");
        }
    }
}

/// Borrowed fields needed to format a single symbol source block as plain text.
#[derive(Debug, Clone, Copy)]
pub struct PlainSymbolView<'a> {
    /// Symbol ID.
    pub id: &'a str,
    /// Symbol kind (`function`, `method`, `class`, `type`, `constant`).
    pub kind: &'a str,
    /// Relative source file path.
    pub file: &'a str,
    /// 1-indexed start line.
    pub line: usize,
    /// 1-indexed end line.
    pub end_line: usize,
    /// Signature header line(s).
    pub signature: &'a str,
    /// Optional docstring or doc comment.
    pub docstring: &'a str,
    /// Optional file import header block for `--bundle`.
    pub imports: Option<&'a str>,
    /// Context lines immediately preceding the symbol.
    pub context_before: &'a str,
    /// Full symbol source text.
    pub source: &'a str,
    /// Context lines immediately following the symbol.
    pub context_after: &'a str,
    /// Optional drift or verification warning.
    pub warning: Option<&'a str>,
}

/// Formats a single symbol source view with optional imports and surrounding
/// context lines.
pub fn format_plain_symbol(view: &PlainSymbolView<'_>) -> String {
    let mut out = String::new();
    if let Some(warn) = view.warning {
        let _ = writeln!(out, "warning: {warn}");
    }
    let _ = writeln!(out, "id: {}", view.id);
    let _ = writeln!(
        out,
        "kind: {} | file: {}:{}-{}",
        view.kind, view.file, view.line, view.end_line
    );
    let _ = writeln!(out, "signature: {}", view.signature);
    if !view.docstring.is_empty() {
        let _ = writeln!(out, "docstring: {}", view.docstring);
    }
    if let Some(imp) = view.imports
        && !imp.is_empty()
    {
        let _ = writeln!(out, "\n---imports---\n{imp}\n---/imports---");
    }
    if !view.context_before.is_empty() {
        let _ = writeln!(
            out,
            "\n---context_before---\n{}\n---/context_before---",
            view.context_before
        );
    }
    let _ = writeln!(out, "\n---source---\n{}\n---/source---", view.source);
    if !view.context_after.is_empty() {
        let _ = writeln!(
            out,
            "---context_after---\n{}\n---/context_after---",
            view.context_after
        );
    }
    out.trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    struct SampleRow {
        id: String,
        line: usize,
        signature: String,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    struct SampleResponse {
        repo: String,
        results: Vec<SampleRow>,
    }

    #[test]
    fn test_toon_v4_round_trip_and_escaping() {
        let payload = SampleResponse {
            repo: "munchrs-1234abcd".to_string(),
            results: vec![
                SampleRow {
                    id: "src/lib.rs::parse#function".to_string(),
                    line: 12,
                    signature: "fn parse(a: i32, b: &str) -> Result<A | B>".to_string(),
                },
                SampleRow {
                    id: "src/edge.rs::tricky#function".to_string(),
                    line: 42,
                    signature: "true".to_string(),
                },
                SampleRow {
                    id: "src/edge.rs::quoted#function".to_string(),
                    line: 99,
                    signature: "fn \"quoted\"(x: null)\n  -> 123".to_string(),
                },
            ],
        };

        let encoded = encode_toon(&payload).unwrap();
        // Pipe delimiter must appear in the array length bracket per TOON v4.4.
        assert!(
            encoded.contains("[3|]{id|line|signature}:"),
            "got:\n{encoded}"
        );
        let decoded: SampleResponse = toon_format::decode_default(&encoded).unwrap();
        assert_eq!(decoded, payload);
    }

    #[test]
    fn test_plain_file_tree() {
        let files = vec![
            TreeFileEntry {
                path: "src/main.rs".into(),
                language: "rust".into(),
                symbol_count: 3,
            },
            TreeFileEntry {
                path: "src/parser/mod.rs".into(),
                language: "rust".into(),
                symbol_count: 1,
            },
        ];
        let tree = format_plain_file_tree(&files, "");
        assert!(tree.contains("src/\n"));
        assert!(tree.contains("  parser/\n"));
        assert!(tree.contains("    mod.rs [rust, 1 symbols]\n"));
        assert!(tree.contains("  main.rs [rust, 3 symbols]\n"));
    }
}
