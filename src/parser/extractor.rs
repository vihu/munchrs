//! Generic tree-sitter symbol extractor and parser factory.

use super::beam::{parse_elixir_symbols, parse_erlang_symbols};
use super::cpp::{
    extract_cpp_name, extract_cpp_namespace_name, is_cpp_function_declaration,
    is_cpp_type_container, nearest_cpp_template_wrapper, parse_cpp_symbols,
};
use super::graph::extract_graph_info;
use super::languages::{LANGUAGE_REGISTRY, LanguageSpec, display_language};
use super::symbols::{ParsedFile, Symbol, compute_content_hash, make_symbol_id};
use crate::summarizer::truncate_chars;
use std::collections::{HashMap, HashSet};
use tree_sitter::{Node, Parser, Tree};

/// Maximum signature character length for extracted constants.
const MAX_CONSTANT_SIG_CHARS: usize = 100;

/// JS/TS variable initializer kinds treated as function symbols.
const VARIABLE_FUNCTION_TYPES: &[&str] = &[
    "arrow_function",
    "function_expression",
    "generator_function",
];

/// Parses source code and extracts symbols, imports, and call/type references.
pub fn parse_file(content: &str, filename: &str, language: &str) -> ParsedFile {
    let Some(spec) = LANGUAGE_REGISTRY.get(language) else {
        return ParsedFile::default();
    };

    let source_bytes = content.as_bytes();

    let (mut symbols, tree, effective_lang) = match language {
        "cpp" => parse_cpp_symbols(source_bytes, filename),
        "elixir" => {
            let (syms, t) = parse_elixir_symbols(source_bytes, filename);
            (syms, t, "elixir")
        }
        "erlang" => {
            let (syms, t) = parse_erlang_symbols(source_bytes, filename);
            (syms, t, "erlang")
        }
        _ => {
            let (syms, t) = parse_with_spec(source_bytes, filename, language, spec);
            (syms, t, display_language(language))
        }
    };

    disambiguate_overloads(&mut symbols);

    let (imports, imports_text, references) = match tree {
        Some(ref parsed_tree) => {
            extract_graph_info(parsed_tree, source_bytes, effective_lang, &symbols)
        }
        None => (Vec::new(), String::new(), Vec::new()),
    };

    ParsedFile {
        symbols,
        imports,
        references,
        imports_text,
    }
}

/// Parses `source_bytes` with the named tree-sitter grammar.
pub(crate) fn parse_tree(ts_language: &str, source_bytes: &[u8]) -> Option<Tree> {
    let mut parser = get_parser(ts_language)?;
    parser.parse(source_bytes, None)
}

fn get_parser(ts_language: &str) -> Option<Parser> {
    let mut parser = Parser::new();

    let ok = match ts_language {
        "python" => parser.set_language(&tree_sitter_python::LANGUAGE.into()),
        "javascript" => parser.set_language(&tree_sitter_javascript::LANGUAGE.into()),
        "typescript" => parser.set_language(&tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into()),
        "tsx" => parser.set_language(&tree_sitter_typescript::LANGUAGE_TSX.into()),
        "go" => parser.set_language(&tree_sitter_go::LANGUAGE.into()),
        "rust" => parser.set_language(&tree_sitter_rust::LANGUAGE.into()),
        "java" => parser.set_language(&tree_sitter_java::LANGUAGE.into()),
        "php" => parser.set_language(&tree_sitter_php::LANGUAGE_PHP.into()),
        "c" => parser.set_language(&tree_sitter_c::LANGUAGE.into()),
        "cpp" => parser.set_language(&tree_sitter_cpp::LANGUAGE.into()),
        "c_sharp" | "csharp" => parser.set_language(&tree_sitter_c_sharp::LANGUAGE.into()),
        "swift" => parser.set_language(&tree_sitter_swift::LANGUAGE.into()),
        "dart" => parser.set_language(&tree_sitter_dart::language()),
        "elixir" => parser.set_language(&tree_sitter_elixir::LANGUAGE.into()),
        "erlang" => parser.set_language(&tree_sitter_erlang::LANGUAGE.into()),
        _ => return None,
    };

    ok.ok().map(|()| parser)
}

fn parse_with_spec(
    source_bytes: &[u8],
    filename: &str,
    language: &str,
    spec: &LanguageSpec,
) -> (Vec<Symbol>, Option<Tree>) {
    let Some(tree) = parse_tree(spec.ts_language, source_bytes) else {
        return (Vec::new(), None);
    };

    let display_lang = display_language(language);
    let mut symbols = Vec::new();
    walk_tree(
        tree.root_node(),
        spec,
        source_bytes,
        filename,
        display_lang,
        &mut symbols,
        None,
        &[],
        0,
    );
    (symbols, Some(tree))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn walk_tree(
    node: Node<'_>,
    spec: &LanguageSpec,
    source_bytes: &[u8],
    filename: &str,
    language: &str,
    symbols: &mut Vec<Symbol>,
    parent_symbol: Option<&Symbol>,
    scope_parts: &[String],
    class_scope_depth: usize,
) {
    if node.kind() == "function_signature"
        && let Some(parent) = node.parent()
        && parent.kind() == "method_signature"
    {
        return;
    }

    let is_cpp = language == "cpp";
    let mut local_scope_parts = scope_parts.to_vec();
    let mut next_parent = parent_symbol;
    let mut next_class_scope_depth = class_scope_depth;
    let mut extracted_symbol: Option<Symbol> = None;

    if is_cpp
        && node.kind() == "namespace_definition"
        && let Some(ns_name) = extract_cpp_namespace_name(node, source_bytes)
    {
        local_scope_parts.push(ns_name);
    }

    if spec.symbol_node_types.contains_key(node.kind()) {
        let skip = is_cpp
            && (node.kind() == "declaration" || node.kind() == "field_declaration")
            && !is_cpp_function_declaration(node);

        if !skip
            && let Some(sym) = extract_symbol(
                node,
                spec,
                source_bytes,
                filename,
                language,
                parent_symbol,
                &local_scope_parts,
                class_scope_depth,
            )
        {
            symbols.push(sym.clone());
            if is_cpp {
                if is_cpp_type_container(node) {
                    extracted_symbol = Some(sym);
                    next_class_scope_depth = class_scope_depth + 1;
                }
            } else {
                extracted_symbol = Some(sym);
            }
        }
    }

    if let Some(ref sym) = extracted_symbol {
        next_parent = Some(sym);
    }

    if node.kind() == "variable_declarator"
        && (language == "javascript" || language == "typescript")
        && let Some(var_func) =
            extract_variable_function(node, spec, source_bytes, filename, language, parent_symbol)
    {
        symbols.push(var_func);
    }

    if spec.constant_patterns.contains(&node.kind())
        && parent_symbol.is_none()
        && let Some(const_symbol) = extract_constant(node, source_bytes, filename, language)
    {
        symbols.push(const_symbol);
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        walk_tree(
            child,
            spec,
            source_bytes,
            filename,
            language,
            symbols,
            next_parent,
            &local_scope_parts,
            next_class_scope_depth,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn extract_symbol(
    node: Node<'_>,
    spec: &LanguageSpec,
    source_bytes: &[u8],
    filename: &str,
    language: &str,
    parent_symbol: Option<&Symbol>,
    scope_parts: &[String],
    class_scope_depth: usize,
) -> Option<Symbol> {
    let mut kind = (*spec.symbol_node_types.get(node.kind())?).to_string();

    if node.has_error() {
        return None;
    }

    let name = extract_name(node, spec, source_bytes)?;
    if name.is_empty() {
        return None;
    }

    let qualified_name = if language == "cpp" {
        if kind == "function" && class_scope_depth > 0 {
            kind = "method".to_string();
        }
        if let Some(parent) = parent_symbol {
            format!("{}.{name}", parent.qualified_name)
        } else if !scope_parts.is_empty() {
            let mut parts = scope_parts.to_vec();
            parts.push(name.clone());
            parts.join(".")
        } else {
            name.clone()
        }
    } else if let Some(parent) = parent_symbol {
        if kind == "function" {
            kind = "method".to_string();
        }
        format!("{}.{name}", parent.name)
    } else {
        name.clone()
    };

    let signature_node = if language == "cpp" {
        nearest_cpp_template_wrapper(node).unwrap_or(node)
    } else {
        node
    };

    let signature = build_signature(signature_node, source_bytes);
    let docstring = extract_docstring(signature_node, spec, source_bytes);
    let decorators = extract_decorators(node, spec, source_bytes);

    let start_node = signature_node;
    let mut end_byte = node.end_byte();
    let mut end_line_num = node.end_position().row + 1;

    if (node.kind() == "function_signature" || node.kind() == "method_signature")
        && let Some(next_sib) = node.next_named_sibling()
        && next_sib.kind() == "function_body"
    {
        end_byte = next_sib.end_byte();
        end_line_num = next_sib.end_position().row + 1;
    }

    let symbol_bytes = &source_bytes[start_node.start_byte()..end_byte];
    let c_hash = compute_content_hash(symbol_bytes);

    Some(Symbol {
        id: make_symbol_id(filename, &qualified_name, &kind),
        file: filename.to_string(),
        name,
        qualified_name,
        kind,
        language: language.to_string(),
        signature,
        docstring,
        summary: String::new(),
        decorators,
        keywords: Vec::new(),
        parent: parent_symbol.map(|p| p.id.clone()),
        line: start_node.start_position().row + 1,
        end_line: end_line_num,
        byte_offset: start_node.start_byte(),
        byte_length: end_byte - start_node.start_byte(),
        content_hash: c_hash,
    })
}

fn extract_name(node: Node<'_>, spec: &LanguageSpec, source_bytes: &[u8]) -> Option<String> {
    if node.kind() == "impl_item" && spec.ts_language == "rust" {
        let type_node = node.child_by_field_name("type")?;
        let type_name = node_text(type_node, source_bytes);
        if let Some(trait_node) = node.child_by_field_name("trait") {
            let trait_name = node_text(trait_node, source_bytes);
            return Some(format!("{trait_name} for {type_name}"));
        }
        return Some(type_name);
    }

    if node.kind() == "fun_decl" {
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            if child.kind() == "function_clause" {
                let mut inner_cursor = child.walk();
                for inner in child.children(&mut inner_cursor) {
                    if inner.kind() == "atom" {
                        return Some(node_text(inner, source_bytes));
                    }
                }
            }
        }
        return None;
    }

    if (node.kind() == "type_alias" || node.kind() == "opaque") && spec.ts_language == "erlang" {
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            if child.kind() == "type_name" {
                let mut inner_cursor = child.walk();
                for inner in child.children(&mut inner_cursor) {
                    if inner.kind() == "atom" {
                        return Some(node_text(inner, source_bytes));
                    }
                }
            }
        }
        return None;
    }

    if node.kind() == "record_decl" {
        return find_child_by_kind(node, "atom").map(|c| node_text(c, source_bytes));
    }

    if node.kind() == "type_declaration" {
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            if child.kind() == "type_spec"
                && let Some(name_node) = child.child_by_field_name("name")
            {
                return Some(node_text(name_node, source_bytes));
            }
        }
        return None;
    }

    if node.kind() == "mixin_declaration" {
        return find_child_by_kind(node, "identifier").map(|c| node_text(c, source_bytes));
    }

    if node.kind() == "method_signature" {
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            if (child.kind() == "function_signature" || child.kind() == "getter_signature")
                && let Some(name_node) = child.child_by_field_name("name")
            {
                return Some(node_text(name_node, source_bytes));
            }
        }
        return None;
    }

    if node.kind() == "type_alias" && spec.ts_language == "dart" {
        return find_child_by_kind(node, "type_identifier").map(|c| node_text(c, source_bytes));
    }

    let field_name = spec.name_fields.get(node.kind())?;
    let name_node = node.child_by_field_name(field_name)?;

    if spec.ts_language == "cpp" {
        return extract_cpp_name(name_node, source_bytes);
    }

    let mut current = name_node;
    while matches!(
        current.kind(),
        "function_declarator" | "pointer_declarator" | "reference_declarator"
    ) {
        if let Some(inner) = current.child_by_field_name("declarator") {
            current = inner;
        } else {
            break;
        }
    }

    Some(node_text(current, source_bytes))
}

fn build_signature(node: Node<'_>, source_bytes: &[u8]) -> String {
    let end_byte = if node.kind() == "template_declaration" {
        let inner = node.child_by_field_name("declaration").or_else(|| {
            let count = node.named_child_count();
            if count > 0 {
                node.named_child((count - 1) as u32)
            } else {
                None
            }
        });

        if let Some(inner) = inner {
            inner
                .child_by_field_name("body")
                .map_or_else(|| inner.end_byte(), |b| b.start_byte())
        } else {
            node.end_byte()
        }
    } else if let Some(body) = node.child_by_field_name("body") {
        body.start_byte()
    } else {
        node.end_byte()
    };

    let sig_bytes = &source_bytes[node.start_byte()..end_byte];
    let sig_text = String::from_utf8_lossy(sig_bytes).trim().to_string();
    sig_text
        .trim_end_matches(|c: char| "{: \n\t".contains(c))
        .to_string()
}

fn extract_docstring(node: Node<'_>, spec: &LanguageSpec, source_bytes: &[u8]) -> String {
    match spec.docstring_strategy {
        "next_sibling_string" => extract_python_docstring(node, source_bytes),
        "preceding_comment" => extract_preceding_comments(node, source_bytes),
        _ => String::new(),
    }
}

fn extract_python_docstring(node: Node<'_>, source_bytes: &[u8]) -> String {
    let Some(body) = node.child_by_field_name("body") else {
        return String::new();
    };

    if body.child_count() == 0 {
        return String::new();
    }

    let mut cursor = body.walk();
    for child in body.children(&mut cursor) {
        if child.kind() == "expression_statement" {
            if let Some(expr) = child.child_by_field_name("expression")
                && expr.kind() == "string"
            {
                return strip_quotes(&node_text(expr, source_bytes));
            }
            if child.child_count() > 0
                && let Some(first) = child.child(0)
                && (first.kind() == "string" || first.kind() == "concatenated_string")
            {
                return strip_quotes(&node_text(first, source_bytes));
            }
        } else if child.kind() == "string" {
            return strip_quotes(&node_text(child, source_bytes));
        }
    }

    String::new()
}

pub(crate) fn strip_quotes(text: &str) -> String {
    let t = text.trim();
    if t.len() >= 6 && t.starts_with("\"\"\"") && t.ends_with("\"\"\"") {
        return t[3..t.len() - 3].trim().to_string();
    }
    if t.len() >= 6 && t.starts_with("'''") && t.ends_with("'''") {
        return t[3..t.len() - 3].trim().to_string();
    }
    if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') {
        return t[1..t.len() - 1].trim().to_string();
    }
    if t.len() >= 2 && t.starts_with('\'') && t.ends_with('\'') {
        return t[1..t.len() - 1].trim().to_string();
    }
    t.to_string()
}

fn extract_preceding_comments(node: Node<'_>, source_bytes: &[u8]) -> String {
    let mut comments = Vec::new();
    let mut prev = node.prev_named_sibling();

    while let Some(p) = prev {
        if matches!(
            p.kind(),
            "annotation" | "marker_annotation" | "attribute_item" | "decorator"
        ) {
            prev = p.prev_named_sibling();
            continue;
        }
        break;
    }

    while let Some(p) = prev {
        if matches!(
            p.kind(),
            "comment" | "line_comment" | "block_comment" | "documentation_comment"
        ) {
            comments.insert(0, node_text(p, source_bytes));
            prev = p.prev_named_sibling();
        } else {
            break;
        }
    }

    if comments.is_empty() {
        return String::new();
    }

    clean_comment_markers(&comments.join("\n"))
}

pub(crate) fn clean_comment_markers(text: &str) -> String {
    let mut cleaned = Vec::new();
    for line in text.lines() {
        let mut l = line.trim().to_string();
        if l.starts_with("/**") {
            l = l[3..].to_string();
        } else if l.starts_with("/*") {
            l = l[2..].to_string();
        } else if l.starts_with("///") || l.starts_with("//!") {
            l = l[3..].to_string();
        } else if l.starts_with("//") || l.starts_with("%%") {
            l = l[2..].to_string();
        } else if l.starts_with('%') || l.starts_with('*') {
            l = l[1..].to_string();
        }
        if l.ends_with("*/") {
            l = l[..l.len() - 2].to_string();
        }
        cleaned.push(l.trim().to_string());
    }
    cleaned.join("\n").trim().to_string()
}

fn extract_decorators(node: Node<'_>, spec: &LanguageSpec, source_bytes: &[u8]) -> Vec<String> {
    let Some(decorator_type) = spec.decorator_node_type else {
        return Vec::new();
    };

    let mut decorators = Vec::new();

    if spec.decorator_from_children {
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            if child.kind() == decorator_type {
                decorators.push(node_text(child, source_bytes));
            }
        }
    } else {
        let mut prev = node.prev_named_sibling();
        while let Some(p) = prev {
            if p.kind() == decorator_type {
                decorators.insert(0, node_text(p, source_bytes));
                prev = p.prev_named_sibling();
            } else {
                break;
            }
        }
    }

    decorators
}

fn extract_variable_function(
    node: Node<'_>,
    spec: &LanguageSpec,
    source_bytes: &[u8],
    filename: &str,
    language: &str,
    parent_symbol: Option<&Symbol>,
) -> Option<Symbol> {
    let name_node = node.child_by_field_name("name")?;
    if name_node.kind() != "identifier" {
        return None;
    }

    let value_node = node.child_by_field_name("value")?;
    if !VARIABLE_FUNCTION_TYPES.contains(&value_node.kind()) {
        return None;
    }

    let name = node_text(name_node, source_bytes);

    let (kind, qualified_name) = match parent_symbol {
        Some(parent) => ("method".to_string(), format!("{}.{name}", parent.name)),
        None => ("function".to_string(), name.clone()),
    };

    let mut sig_node = node;
    if let Some(parent) = node.parent()
        && matches!(
            parent.kind(),
            "lexical_declaration" | "export_statement" | "variable_declaration"
        )
    {
        sig_node = parent;
    }
    if let Some(parent) = sig_node.parent()
        && parent.kind() == "export_statement"
    {
        sig_node = parent;
    }

    let signature = build_signature(sig_node, source_bytes);
    let docstring = extract_docstring(sig_node, spec, source_bytes);

    let start_byte = sig_node.start_byte();
    let end_byte = sig_node.end_byte();
    let c_hash = compute_content_hash(&source_bytes[start_byte..end_byte]);

    Some(Symbol {
        id: make_symbol_id(filename, &qualified_name, &kind),
        file: filename.to_string(),
        name,
        qualified_name,
        kind,
        language: language.to_string(),
        signature,
        docstring,
        summary: String::new(),
        decorators: Vec::new(),
        keywords: Vec::new(),
        parent: parent_symbol.map(|p| p.id.clone()),
        line: sig_node.start_position().row + 1,
        end_line: sig_node.end_position().row + 1,
        byte_offset: start_byte,
        byte_length: end_byte - start_byte,
        content_hash: c_hash,
    })
}

fn extract_constant(
    node: Node<'_>,
    source_bytes: &[u8],
    filename: &str,
    language: &str,
) -> Option<Symbol> {
    fn is_upper_case_name(name: &str) -> bool {
        !name.is_empty()
            && (name
                .chars()
                .all(|c| c.is_uppercase() || c == '_' || c.is_ascii_digit())
                || (name.len() > 1
                    && name.chars().next().is_some_and(char::is_uppercase)
                    && name.contains('_')))
    }

    let name = match node.kind() {
        "assignment" => {
            let left = node.child_by_field_name("left")?;
            if left.kind() != "identifier" {
                return None;
            }
            node_text(left, source_bytes)
        }
        "preproc_def" | "const_item" | "static_item" => {
            let name_node = node.child_by_field_name("name")?;
            node_text(name_node, source_bytes)
        }
        "property_declaration" => {
            let binding = find_child_by_kind(node, "value_binding_pattern")?;
            let mutability = binding.child_by_field_name("mutability")?;
            if node_text(mutability, source_bytes) != "let" {
                return None;
            }
            let pattern = node.child_by_field_name("name")?;
            let name_node = pattern
                .child_by_field_name("bound_identifier")
                .or_else(|| find_child_by_kind(pattern, "simple_identifier"))?;
            node_text(name_node, source_bytes)
        }
        _ => return None,
    };

    if !is_upper_case_name(&name) {
        return None;
    }

    let raw_sig = node_text(node, source_bytes);
    let signature = truncate_chars(&raw_sig, MAX_CONSTANT_SIG_CHARS);
    let const_bytes = &source_bytes[node.start_byte()..node.end_byte()];
    let c_hash = compute_content_hash(const_bytes);

    Some(Symbol {
        id: make_symbol_id(filename, &name, "constant"),
        file: filename.to_string(),
        name: name.clone(),
        qualified_name: name,
        kind: "constant".to_string(),
        language: language.to_string(),
        signature,
        docstring: String::new(),
        summary: String::new(),
        decorators: Vec::new(),
        keywords: Vec::new(),
        parent: None,
        line: node.start_position().row + 1,
        end_line: node.end_position().row + 1,
        byte_offset: node.start_byte(),
        byte_length: node.end_byte() - node.start_byte(),
        content_hash: c_hash,
    })
}

fn disambiguate_overloads(symbols: &mut [Symbol]) {
    let mut id_counts: HashMap<String, usize> = HashMap::new();
    for sym in symbols.iter() {
        *id_counts.entry(sym.id.clone()).or_insert(0) += 1;
    }

    let duplicated: HashSet<String> = id_counts
        .into_iter()
        .filter(|&(_, count)| count > 1)
        .map(|(id, _)| id)
        .collect();

    if duplicated.is_empty() {
        return;
    }

    let mut ordinals: HashMap<String, usize> = HashMap::new();
    for sym in symbols.iter_mut() {
        if duplicated.contains(&sym.id) {
            let ordinal = ordinals.entry(sym.id.clone()).or_insert(0);
            *ordinal += 1;
            sym.id = format!("{}~{ordinal}", sym.id);
        }
    }
}

pub(crate) fn find_child_by_kind<'a>(node: Node<'a>, kind: &str) -> Option<Node<'a>> {
    let mut cursor = node.walk();
    node.children(&mut cursor).find(|c| c.kind() == kind)
}

pub(crate) fn node_text(node: Node<'_>, source_bytes: &[u8]) -> String {
    String::from_utf8_lossy(&source_bytes[node.start_byte()..node.end_byte()])
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tsx_component_extraction() {
        let code = r#"
import React from "react";

export function Button({ label }: { label: string }) {
    return <button className="btn">{label}</button>;
}

export const Badge = ({ text }: { text: string }) => <span>{text}</span>;
"#;
        let parsed = parse_file(code, "src/Button.tsx", "tsx");
        assert!(
            parsed
                .symbols
                .iter()
                .any(|s| s.name == "Button" && s.language == "typescript"),
            "expected Button component, got {:?}",
            parsed.symbols
        );
        assert!(parsed.symbols.iter().any(|s| s.name == "Badge"));
        assert!(parsed.imports.iter().any(|i| i.target == "react"));
        assert!(parsed.imports_text.contains("import React"));
    }

    #[test]
    fn test_utf8_constant_truncation_no_panic() {
        let code = format!("GREETING = \"{}\"\n", "こんにちは世界".repeat(20));
        let parsed = parse_file(&code, "const.py", "python");
        let sym = parsed
            .symbols
            .iter()
            .find(|s| s.name == "GREETING")
            .unwrap();
        assert_eq!(sym.signature.chars().count(), MAX_CONSTANT_SIG_CHARS);
    }

    #[test]
    fn test_all_14_languages_extract_symbols() {
        let cases: &[(&str, &str, &str, &str)] = &[
            (
                "app.py",
                "python",
                "import os\ndef greet(name):\n    \"\"\"Say hi.\"\"\"\n    return os.path.join(name)\n",
                "greet",
            ),
            (
                "app.js",
                "javascript",
                "import { foo } from './bar';\nfunction hello() { return foo(); }\n",
                "hello",
            ),
            (
                "app.ts",
                "typescript",
                "interface User { id: number; }\nfunction getUser(): User { return { id: 1 }; }\n",
                "getUser",
            ),
            (
                "main.go",
                "go",
                "package main\nimport \"fmt\"\nfunc Run() { fmt.Println(\"hi\") }\n",
                "Run",
            ),
            (
                "lib.rs",
                "rust",
                "use std::io;\n/// Runs app.\npub struct App;\nimpl App { pub fn run(&self) { helper(); } }\nfn helper() {}\n",
                "run",
            ),
            (
                "App.java",
                "java",
                "import java.util.List;\nclass App { void run() {} }\n",
                "App",
            ),
            (
                "app.php",
                "php",
                "<?php\nfunction hello() { return 1; }\n",
                "hello",
            ),
            (
                "app.dart",
                "dart",
                "import 'dart:core';\nvoid greet() {}\n",
                "greet",
            ),
            (
                "App.cs",
                "csharp",
                "using System;\nclass App { void Run() {} }\n",
                "App",
            ),
            (
                "main.c",
                "c",
                "#include <stdio.h>\nint add(int a, int b) { return a + b; }\n",
                "add",
            ),
            (
                "main.cpp",
                "cpp",
                "#include <vector>\nnamespace demo { class Widget { public: void draw() {} }; }\n",
                "Widget",
            ),
            (
                "App.swift",
                "swift",
                "import Foundation\nfunc greet() {}\n",
                "greet",
            ),
            (
                "app.ex",
                "elixir",
                "defmodule Demo do\n  def run(x), do: x\nend\n",
                "run",
            ),
            (
                "app.erl",
                "erlang",
                "-module(demo).\nstart() -> ok.\n",
                "start",
            ),
        ];

        for (file, lang, src, expected) in cases {
            let parsed = parse_file(src, file, lang);
            assert!(
                parsed.symbols.iter().any(|s| s.name == *expected),
                "language {lang} ({file}) did not extract `{expected}`; got {:?}",
                parsed.symbols.iter().map(|s| &s.name).collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn test_rust_imports_and_calls_graph() {
        let code = r#"
use crate::storage::{IndexStore, RepoMeta};

pub fn run() {
    let _ = Slug::parse("abc");
    helper_call();
}

fn helper_call() {}

#[cfg(test)]
mod tests {
    use super::*;
}
"#;
        let parsed = parse_file(code, "src/lib.rs", "rust");
        assert!(
            parsed
                .imports
                .iter()
                .any(|i| i.target == "crate::storage::IndexStore")
        );
        assert!(
            parsed
                .imports
                .iter()
                .any(|i| i.target == "crate::storage::RepoMeta")
        );
        assert!(
            !parsed.imports_text.contains("use super::*;"),
            "test module imports should not appear in bundle imports_text: {}",
            parsed.imports_text
        );
        assert!(
            parsed
                .references
                .iter()
                .any(|r| r.target_name == "Slug" && r.kind == crate::parser::ReferenceKind::Ref),
            "expected qualifier ref for Slug::parse, got {:?}",
            parsed.references
        );
        assert!(
            parsed
                .references
                .iter()
                .any(|r| r.target_name == "helper_call"
                    && r.caller_symbol_id.as_deref() == Some("src/lib.rs::run#function"))
        );
    }

    #[test]
    fn test_erlang_comment_markers() {
        assert_eq!(
            clean_comment_markers("%% @doc Starts the server."),
            "@doc Starts the server."
        );
        assert_eq!(clean_comment_markers("% simple comment"), "simple comment");
    }
}
