//! AST-based import statement and symbol call/reference extraction.

use super::extractor::node_text;
use super::symbols::{ImportRef, ReferenceKind, Symbol, SymbolRef};
use std::collections::HashSet;
use tree_sitter::{Node, Tree};

/// AST node kinds representing import, use, or include directives.
const IMPORT_NODE_KINDS: &[&str] = &[
    "use_declaration",
    "import_statement",
    "import_from_statement",
    "import_declaration",
    "preproc_include",
    "using_directive",
    "namespace_use_declaration",
    "import_or_export",
    "include_attribute",
    "include_lib_attribute",
];

/// AST node kinds representing function or method invocations.
const CALL_NODE_KINDS: &[&str] = &[
    "call_expression",
    "call",
    "method_invocation",
    "invocation_expression",
    "function_call_expression",
    "member_call_expression",
    "scoped_call_expression",
];

/// AST node kinds representing type or value identifier references.
const REF_NODE_KINDS: &[&str] = &["type_identifier", "generic_type", "scoped_type_identifier"];

/// Extracts file imports, raw import block text, and symbol calls/references.
pub(crate) fn extract_graph_info(
    tree: &Tree,
    source_bytes: &[u8],
    language: &str,
    symbols: &[Symbol],
) -> (Vec<ImportRef>, String, Vec<SymbolRef>) {
    let mut imports = Vec::new();
    let mut raw_import_lines = Vec::new();
    let mut references = Vec::new();
    let mut seen_refs: HashSet<(Option<String>, String, &'static str, usize)> = HashSet::new();

    walk_graph(
        tree.root_node(),
        source_bytes,
        language,
        symbols,
        false,
        &mut imports,
        &mut raw_import_lines,
        &mut references,
        &mut seen_refs,
    );

    let imports_text = raw_import_lines.join("\n");
    (imports, imports_text, references)
}

#[allow(clippy::too_many_arguments)]
fn walk_graph(
    node: Node<'_>,
    source_bytes: &[u8],
    language: &str,
    symbols: &[Symbol],
    in_test_mod: bool,
    imports: &mut Vec<ImportRef>,
    raw_import_lines: &mut Vec<String>,
    references: &mut Vec<SymbolRef>,
    seen_refs: &mut HashSet<(Option<String>, String, &'static str, usize)>,
) {
    let kind = node.kind();
    let in_test_mod =
        in_test_mod || (language == "rust" && is_rust_test_module(node, source_bytes));

    if is_import_node(node, source_bytes, language) {
        let raw = node_text(node, source_bytes);
        let line = node.start_position().row + 1;
        if !raw.is_empty() {
            if !in_test_mod {
                raw_import_lines.push(raw.clone());
            }
            for target in extract_import_targets(&raw, language) {
                imports.push(ImportRef {
                    target,
                    raw: raw.clone(),
                    line,
                });
            }
        }
        return;
    }

    if CALL_NODE_KINDS.contains(&kind) {
        if let Some((qualifier, callee)) = extract_callee_parts(node, source_bytes, language) {
            let line = node.start_position().row + 1;
            let caller = enclosing_symbol_id(symbols, node.start_byte());
            if is_useful_identifier(&callee) {
                let key = (caller.clone(), callee.clone(), "call", line);
                if seen_refs.insert(key) {
                    references.push(SymbolRef {
                        caller_symbol_id: caller.clone(),
                        target_name: callee,
                        kind: ReferenceKind::Call,
                        line,
                    });
                }
            }
            if let Some(qual) = qualifier
                && is_useful_identifier(&qual)
                && !symbols.iter().any(|s| s.line == line && s.name == qual)
            {
                let key = (caller.clone(), qual.clone(), "ref", line);
                if seen_refs.insert(key) {
                    references.push(SymbolRef {
                        caller_symbol_id: caller,
                        target_name: qual,
                        kind: ReferenceKind::Ref,
                        line,
                    });
                }
            }
        }
    } else if REF_NODE_KINDS.contains(&kind) {
        let raw_name = extract_last_segment(&node_text(node, source_bytes));
        if is_useful_identifier(&raw_name) {
            let line = node.start_position().row + 1;
            let caller = enclosing_symbol_id(symbols, node.start_byte());
            // Skip self-definition lines where a type declares itself.
            let is_self_decl = symbols.iter().any(|s| s.line == line && s.name == raw_name);
            if !is_self_decl {
                let key = (caller.clone(), raw_name.clone(), "ref", line);
                if seen_refs.insert(key) {
                    references.push(SymbolRef {
                        caller_symbol_id: caller,
                        target_name: raw_name,
                        kind: ReferenceKind::Ref,
                        line,
                    });
                }
            }
        }
    } else if matches!(kind, "scoped_identifier" | "qualified_identifier") {
        let raw_text = node_text(node, source_bytes);
        if let Some(qual) = extract_type_qualifier(&raw_text)
            && is_useful_identifier(&qual)
        {
            let line = node.start_position().row + 1;
            let caller = enclosing_symbol_id(symbols, node.start_byte());
            let is_self_decl = symbols.iter().any(|s| s.line == line && s.name == qual);
            if !is_self_decl {
                let key = (caller.clone(), qual.clone(), "ref", line);
                if seen_refs.insert(key) {
                    references.push(SymbolRef {
                        caller_symbol_id: caller,
                        target_name: qual,
                        kind: ReferenceKind::Ref,
                        line,
                    });
                }
            }
        }
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        walk_graph(
            child,
            source_bytes,
            language,
            symbols,
            in_test_mod,
            imports,
            raw_import_lines,
            references,
            seen_refs,
        );
    }
}

fn is_rust_test_module(node: Node<'_>, source_bytes: &[u8]) -> bool {
    if node.kind() != "mod_item" {
        return false;
    }
    let mut prev = node.prev_named_sibling();
    while let Some(p) = prev {
        if p.kind() == "attribute_item" {
            let text = node_text(p, source_bytes);
            if text.contains("cfg(test)") {
                return true;
            }
            prev = p.prev_named_sibling();
        } else {
            break;
        }
    }
    false
}

fn is_import_node(node: Node<'_>, source_bytes: &[u8], language: &str) -> bool {
    let kind = node.kind();
    if IMPORT_NODE_KINDS.contains(&kind) {
        return true;
    }
    if language == "elixir"
        && kind == "call"
        && let Some(first) = node.child(0)
        && first.kind() == "identifier"
    {
        let name = node_text(first, source_bytes);
        return matches!(name.as_str(), "alias" | "import" | "require" | "use");
    }
    false
}

/// Extracts normalized module or path targets from an import statement.
fn extract_import_targets(raw: &str, language: &str) -> Vec<String> {
    let trimmed = raw.trim().trim_end_matches(';').trim();
    if trimmed.is_empty() {
        return Vec::new();
    }

    // Quoted paths (JS/TS `from "..."`, Go `"pkg"`, C `#include "..."`, Dart).
    let quoted = extract_quoted_segments(trimmed);
    if !quoted.is_empty()
        && matches!(
            language,
            "javascript" | "typescript" | "tsx" | "go" | "c" | "cpp" | "dart" | "erlang"
        )
    {
        return quoted;
    }

    // Angle-bracket C/C++ includes (`#include <vector>`).
    if matches!(language, "c" | "cpp")
        && let Some(start) = trimmed.find('<')
        && let Some(end) = trimmed[start + 1..].find('>')
    {
        let target = trimmed[start + 1..start + 1 + end].trim();
        if !target.is_empty() {
            return vec![target.to_string()];
        }
    }

    match language {
        "rust" => extract_rust_use_targets(trimmed),
        "python" => extract_python_import_targets(trimmed),
        "elixir" => extract_elixir_import_targets(trimmed),
        _ => {
            // Java, C#, Swift, PHP: strip leading keyword and take module path.
            let cleaned = trimmed
                .trim_start_matches("import static ")
                .trim_start_matches("import ")
                .trim_start_matches("using ")
                .trim_start_matches("use ")
                .split_whitespace()
                .next()
                .unwrap_or("")
                .trim_end_matches(';');
            if cleaned.is_empty() {
                Vec::new()
            } else {
                vec![cleaned.to_string()]
            }
        }
    }
}

fn extract_quoted_segments(text: &str) -> Vec<String> {
    let mut results = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '"' || ch == '\'' {
            let quote = ch;
            let mut buf = String::new();
            for next in chars.by_ref() {
                if next == quote {
                    break;
                }
                buf.push(next);
            }
            let val = buf.trim();
            if !val.is_empty() {
                results.push(val.to_string());
            }
        }
    }
    results
}

fn extract_rust_use_targets(trimmed: &str) -> Vec<String> {
    let body = trimmed
        .trim_start_matches("pub(crate) ")
        .trim_start_matches("pub(super) ")
        .trim_start_matches("pub ")
        .trim_start_matches("use ")
        .trim();

    if let Some(brace_start) = body.find('{') {
        let prefix = body[..brace_start].trim().trim_end_matches("::");
        let inner = body[brace_start + 1..].trim_end_matches('}').trim();
        let mut out = Vec::new();
        for part in inner.split(',') {
            let item = part
                .split(" as ")
                .next()
                .unwrap_or("")
                .trim()
                .trim_matches(|c| c == '{' || c == '}');
            if item.is_empty() || item == "self" {
                if !prefix.is_empty() {
                    out.push(prefix.to_string());
                }
                continue;
            }
            if prefix.is_empty() {
                out.push(item.to_string());
            } else {
                out.push(format!("{prefix}::{item}"));
            }
        }
        if !out.is_empty() {
            return out;
        }
    }

    let single = body.split(" as ").next().unwrap_or(body).trim();
    if single.is_empty() {
        Vec::new()
    } else {
        vec![single.to_string()]
    }
}

fn extract_python_import_targets(trimmed: &str) -> Vec<String> {
    if let Some(rest) = trimmed.strip_prefix("from ") {
        let module = rest.split(" import ").next().unwrap_or("").trim();
        if !module.is_empty() {
            return vec![module.to_string()];
        }
    }
    if let Some(rest) = trimmed.strip_prefix("import ") {
        return rest
            .split(',')
            .filter_map(|part| {
                let item = part.split(" as ").next().unwrap_or("").trim();
                if item.is_empty() {
                    None
                } else {
                    Some(item.to_string())
                }
            })
            .collect();
    }
    Vec::new()
}

fn extract_elixir_import_targets(trimmed: &str) -> Vec<String> {
    let rest = trimmed
        .trim_start_matches("alias ")
        .trim_start_matches("import ")
        .trim_start_matches("require ")
        .trim_start_matches("use ")
        .split(',')
        .next()
        .unwrap_or("")
        .trim();
    if rest.is_empty() {
        Vec::new()
    } else {
        vec![rest.to_string()]
    }
}

fn extract_callee_parts(
    node: Node<'_>,
    source_bytes: &[u8],
    language: &str,
) -> Option<(Option<String>, String)> {
    // Skip Elixir definition macros handled as symbols rather than runtime calls.
    if language == "elixir" && node.kind() == "call" {
        let first = node.child(0)?;
        let text = node_text(first, source_bytes);
        if matches!(
            text.as_str(),
            "defmodule"
                | "def"
                | "defp"
                | "defmacro"
                | "defmacrop"
                | "defdelegate"
                | "defguard"
                | "defguardp"
                | "defstruct"
                | "defimpl"
                | "defprotocol"
        ) {
            return None;
        }
        return Some((extract_type_qualifier(&text), extract_last_segment(&text)));
    }

    let callee_node = node
        .child_by_field_name("function")
        .or_else(|| node.child_by_field_name("name"))
        .or_else(|| node.child_by_field_name("expr"))
        .or_else(|| node.child(0))?;

    let raw = node_text(callee_node, source_bytes);
    let name = extract_last_segment(&raw);
    if name.is_empty() {
        None
    } else {
        Some((extract_type_qualifier(&raw), name))
    }
}

/// Extracts an uppercase type or module qualifier immediately preceding a method
/// or variant name (for example `Slug` from `Slug::parse` or `crate::Slug::new`).
fn extract_type_qualifier(raw: &str) -> Option<String> {
    let without_generics = raw.split('<').next().unwrap_or(raw).trim();
    let segments: Vec<&str> = without_generics
        .split(['.', ':', '/'])
        .map(|s| s.trim().trim_start_matches("->").trim())
        .filter(|s| !s.is_empty())
        .collect();
    if segments.len() < 2 {
        return None;
    }
    let prev = segments[segments.len() - 2];
    let clean: String = prev
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect();
    if clean.chars().next().is_some_and(|c| c.is_ascii_uppercase()) {
        Some(clean)
    } else {
        None
    }
}

fn extract_last_segment(raw: &str) -> String {
    let without_generics = raw.split('<').next().unwrap_or(raw).trim();
    let candidate = without_generics
        .rsplit(['.', ':', '/'])
        .next()
        .unwrap_or(without_generics)
        .trim_start_matches("->")
        .trim();
    candidate
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '?' || *c == '!')
        .collect()
}

fn is_useful_identifier(name: &str) -> bool {
    if name.len() < 2 {
        return false;
    }
    !matches!(
        name,
        "if" | "for"
            | "while"
            | "match"
            | "return"
            | "self"
            | "Self"
            | "super"
            | "this"
            | "None"
            | "Some"
            | "Ok"
            | "Err"
            | "true"
            | "false"
            | "null"
            | "void"
            | "bool"
            | "char"
            | "str"
            | "usize"
            | "isize"
            | "u8"
            | "u16"
            | "u32"
            | "u64"
            | "i8"
            | "i16"
            | "i32"
            | "i64"
            | "f32"
            | "f64"
            | "String"
            | "Vec"
            | "Option"
            | "Result"
            | "HashMap"
            | "HashSet"
    )
}

fn enclosing_symbol_id(symbols: &[Symbol], byte_offset: usize) -> Option<String> {
    // Pick the narrowest (innermost) symbol containing `byte_offset`.
    symbols
        .iter()
        .filter(|s| {
            s.byte_offset <= byte_offset
                && byte_offset < s.byte_offset.saturating_add(s.byte_length)
        })
        .min_by_key(|s| s.byte_length)
        .map(|s| s.id.clone())
}
