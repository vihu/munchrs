//! Elixir and Erlang tree-sitter symbol extractors.

use super::extractor::{find_child_by_kind, node_text, parse_tree, strip_quotes, walk_tree};
use super::languages::LANGUAGE_REGISTRY;
use super::symbols::{Symbol, compute_content_hash, make_symbol_id};
use tree_sitter::{Node, Tree};

/// Parses Elixir modules, functions, macros, structs, and protocols.
pub(crate) fn parse_elixir_symbols(
    source_bytes: &[u8],
    filename: &str,
) -> (Vec<Symbol>, Option<Tree>) {
    let Some(tree) = parse_tree("elixir", source_bytes) else {
        return (Vec::new(), None);
    };
    let mut symbols = Vec::new();
    walk_elixir(tree.root_node(), source_bytes, filename, &mut symbols, None);
    (symbols, Some(tree))
}

/// Parses Erlang module functions, types, opaques, and records.
pub(crate) fn parse_erlang_symbols(
    source_bytes: &[u8],
    filename: &str,
) -> (Vec<Symbol>, Option<Tree>) {
    let Some(spec) = LANGUAGE_REGISTRY.get("erlang") else {
        return (Vec::new(), None);
    };
    let Some(tree) = parse_tree("erlang", source_bytes) else {
        return (Vec::new(), None);
    };

    let mut module_name = None;
    {
        let root = tree.root_node();
        let mut cursor = root.walk();
        for child in root.children(&mut cursor) {
            if child.kind() == "module_attribute"
                && let Some(atom) = find_child_by_kind(child, "atom")
            {
                module_name = Some(node_text(atom, source_bytes));
            }
        }
    }

    let mut symbols = Vec::new();
    walk_tree(
        tree.root_node(),
        spec,
        source_bytes,
        filename,
        "erlang",
        &mut symbols,
        None,
        &[],
        0,
    );

    if let Some(ref module) = module_name {
        for sym in &mut symbols {
            if sym.kind == "function" {
                sym.qualified_name = format!("{module}.{}", sym.name);
                sym.id = make_symbol_id(filename, &sym.qualified_name, &sym.kind);
            }
        }
    }

    (symbols, Some(tree))
}

fn walk_elixir(
    node: Node<'_>,
    source_bytes: &[u8],
    filename: &str,
    symbols: &mut Vec<Symbol>,
    parent: Option<&Symbol>,
) {
    if node.kind() == "call"
        && let Some(first_child) = node.child(0)
        && first_child.kind() == "identifier"
    {
        let macro_name = node_text(first_child, source_bytes);
        match macro_name.as_str() {
            "defmodule" => {
                if let Some(sym) = extract_elixir_module(node, source_bytes, filename, parent) {
                    symbols.push(sym.clone());
                    if let Some(do_block) = find_child_by_kind(node, "do_block") {
                        let mut cursor = do_block.walk();
                        for child in do_block.children(&mut cursor) {
                            walk_elixir(child, source_bytes, filename, symbols, Some(&sym));
                        }
                    }
                }
                return;
            }
            "def" | "defp" | "defmacro" | "defmacrop" | "defdelegate" | "defguard"
            | "defguardp" => {
                if let Some(sym) =
                    extract_elixir_function(node, source_bytes, filename, parent, &macro_name)
                {
                    symbols.push(sym);
                }
                return;
            }
            "defstruct" | "defimpl" | "defprotocol" => {
                if let Some(sym) =
                    extract_elixir_type(node, source_bytes, filename, parent, &macro_name)
                {
                    let sym_clone = sym.clone();
                    symbols.push(sym);
                    if macro_name == "defimpl"
                        && let Some(do_block) = find_child_by_kind(node, "do_block")
                    {
                        let mut cursor = do_block.walk();
                        for child in do_block.children(&mut cursor) {
                            walk_elixir(child, source_bytes, filename, symbols, Some(&sym_clone));
                        }
                    }
                }
                return;
            }
            _ => {}
        }
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        walk_elixir(child, source_bytes, filename, symbols, parent);
    }
}

fn extract_elixir_module(
    node: Node<'_>,
    source_bytes: &[u8],
    filename: &str,
    parent: Option<&Symbol>,
) -> Option<Symbol> {
    let args = find_child_by_kind(node, "arguments")?;
    let alias = find_child_by_kind(args, "alias")?;
    let name = node_text(alias, source_bytes);

    let qualified_name = match parent {
        Some(p) => format!("{}.{name}", p.qualified_name),
        None => name.clone(),
    };

    let signature = format!("defmodule {name}");
    let docstring = extract_elixir_docstring(node, source_bytes, "moduledoc")
        .or_else(|| extract_elixir_docstring(node, source_bytes, "doc"))
        .unwrap_or_default();

    let c_hash = compute_content_hash(&source_bytes[node.start_byte()..node.end_byte()]);

    Some(Symbol {
        id: make_symbol_id(filename, &qualified_name, "class"),
        file: filename.to_string(),
        name,
        qualified_name,
        kind: "class".to_string(),
        language: "elixir".to_string(),
        signature,
        docstring,
        summary: String::new(),
        decorators: Vec::new(),
        keywords: Vec::new(),
        parent: parent.map(|p| p.id.clone()),
        line: node.start_position().row + 1,
        end_line: node.end_position().row + 1,
        byte_offset: node.start_byte(),
        byte_length: node.end_byte() - node.start_byte(),
        content_hash: c_hash,
    })
}

fn extract_elixir_function(
    node: Node<'_>,
    source_bytes: &[u8],
    filename: &str,
    parent: Option<&Symbol>,
    macro_name: &str,
) -> Option<Symbol> {
    let args = find_child_by_kind(node, "arguments")?;
    let name = extract_elixir_def_name(args, source_bytes)?;

    let (kind, qualified_name) = match parent {
        Some(p) => ("method".to_string(), format!("{}.{name}", p.qualified_name)),
        None => ("function".to_string(), name.clone()),
    };

    let args_text = node_text(args, source_bytes);
    let sig_text = args_text.split(", do:").next().unwrap_or(&args_text);
    let signature = format!("{macro_name} {sig_text}");

    let docstring = extract_elixir_docstring(node, source_bytes, "doc").unwrap_or_default();
    let c_hash = compute_content_hash(&source_bytes[node.start_byte()..node.end_byte()]);

    Some(Symbol {
        id: make_symbol_id(filename, &qualified_name, &kind),
        file: filename.to_string(),
        name,
        qualified_name,
        kind,
        language: "elixir".to_string(),
        signature,
        docstring,
        summary: String::new(),
        decorators: Vec::new(),
        keywords: Vec::new(),
        parent: parent.map(|p| p.id.clone()),
        line: node.start_position().row + 1,
        end_line: node.end_position().row + 1,
        byte_offset: node.start_byte(),
        byte_length: node.end_byte() - node.start_byte(),
        content_hash: c_hash,
    })
}

fn extract_elixir_type(
    node: Node<'_>,
    source_bytes: &[u8],
    filename: &str,
    parent: Option<&Symbol>,
    macro_name: &str,
) -> Option<Symbol> {
    let args = find_child_by_kind(node, "arguments")?;

    let name = if macro_name == "defstruct" {
        "defstruct".to_string()
    } else {
        find_child_by_kind(args, "alias")
            .map(|a| node_text(a, source_bytes))
            .unwrap_or_else(|| macro_name.to_string())
    };

    let qualified_name = match parent {
        Some(p) => format!("{}.{name}", p.qualified_name),
        None => name.clone(),
    };

    let args_text = node_text(args, source_bytes);
    let signature = format!("{macro_name} {args_text}");
    let c_hash = compute_content_hash(&source_bytes[node.start_byte()..node.end_byte()]);

    Some(Symbol {
        id: make_symbol_id(filename, &qualified_name, "type"),
        file: filename.to_string(),
        name,
        qualified_name,
        kind: "type".to_string(),
        language: "elixir".to_string(),
        signature,
        docstring: String::new(),
        summary: String::new(),
        decorators: Vec::new(),
        keywords: Vec::new(),
        parent: parent.map(|p| p.id.clone()),
        line: node.start_position().row + 1,
        end_line: node.end_position().row + 1,
        byte_offset: node.start_byte(),
        byte_length: node.end_byte() - node.start_byte(),
        content_hash: c_hash,
    })
}

fn extract_elixir_def_name(args: Node<'_>, source_bytes: &[u8]) -> Option<String> {
    let mut cursor = args.walk();
    for child in args.children(&mut cursor) {
        match child.kind() {
            "call" => {
                if let Some(id) = child.child(0)
                    && id.kind() == "identifier"
                {
                    return Some(node_text(id, source_bytes));
                }
            }
            "identifier" => return Some(node_text(child, source_bytes)),
            "binary_operator" => {
                if let Some(call) = find_child_by_kind(child, "call")
                    && let Some(id) = call.child(0)
                    && id.kind() == "identifier"
                {
                    return Some(node_text(id, source_bytes));
                }
            }
            _ => {}
        }
    }
    None
}

fn extract_elixir_docstring(
    node: Node<'_>,
    source_bytes: &[u8],
    attr_name: &str,
) -> Option<String> {
    if attr_name == "moduledoc" {
        let do_block = find_child_by_kind(node, "do_block")?;
        let mut cursor = do_block.walk();
        for child in do_block.children(&mut cursor) {
            if child.kind() == "unary_operator"
                && let Some(doc) = try_extract_elixir_attr(child, source_bytes, attr_name)
            {
                return Some(doc);
            }
        }
        return None;
    }

    let mut prev = node.prev_named_sibling();
    while let Some(p) = prev {
        if p.kind() == "unary_operator" {
            if let Some(doc) = try_extract_elixir_attr(p, source_bytes, attr_name) {
                return Some(doc);
            }
            break;
        }
        if p.kind() != "comment" {
            break;
        }
        prev = p.prev_named_sibling();
    }
    None
}

fn try_extract_elixir_attr(node: Node<'_>, source_bytes: &[u8], attr_name: &str) -> Option<String> {
    let call = find_child_by_kind(node, "call")?;
    let id = call.child(0)?;
    if id.kind() != "identifier" || node_text(id, source_bytes) != attr_name {
        return None;
    }

    let args = find_child_by_kind(call, "arguments")?;
    let string_node = find_child_by_kind(args, "string")?;

    if let Some(content) = find_child_by_kind(string_node, "quoted_content") {
        return Some(node_text(content, source_bytes));
    }

    let text = node_text(string_node, source_bytes);
    Some(strip_quotes(&text))
}
