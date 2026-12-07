//! C and C++ specific tree-sitter extraction helpers.

use super::extractor::{node_text, parse_tree, walk_tree};
use super::languages::LANGUAGE_REGISTRY;
use super::symbols::Symbol;
use tree_sitter::{Node, Tree};

/// Parses a C++ source or `.h` header file, auto-detecting C vs C++ for headers.
pub(crate) fn parse_cpp_symbols(
    source_bytes: &[u8],
    filename: &str,
) -> (Vec<Symbol>, Option<Tree>, &'static str) {
    let Some(cpp_spec) = LANGUAGE_REGISTRY.get("cpp") else {
        return (Vec::new(), None, "cpp");
    };

    let mut cpp_symbols = Vec::new();
    let mut cpp_error_nodes: usize = usize::MAX;
    let cpp_tree = parse_tree("cpp", source_bytes);

    if let Some(ref tree) = cpp_tree {
        cpp_error_nodes = count_error_nodes(tree.root_node());
        walk_tree(
            tree.root_node(),
            cpp_spec,
            source_bytes,
            filename,
            "cpp",
            &mut cpp_symbols,
            None,
            &[],
            0,
        );
    }

    if !filename.to_lowercase().ends_with(".h") {
        return (cpp_symbols, cpp_tree, "cpp");
    }

    let Some(c_spec) = LANGUAGE_REGISTRY.get("c") else {
        return (cpp_symbols, cpp_tree, "cpp");
    };

    let mut c_symbols = Vec::new();
    let mut c_error_nodes: usize = usize::MAX;
    let c_tree = parse_tree("c", source_bytes);

    if let Some(ref tree) = c_tree {
        c_error_nodes = count_error_nodes(tree.root_node());
        walk_tree(
            tree.root_node(),
            c_spec,
            source_bytes,
            filename,
            "c",
            &mut c_symbols,
            None,
            &[],
            0,
        );
    }

    if !cpp_symbols.is_empty() && c_symbols.is_empty() {
        return (cpp_symbols, cpp_tree, "cpp");
    }
    if !c_symbols.is_empty() && cpp_symbols.is_empty() {
        return (c_symbols, c_tree, "c");
    }
    if cpp_symbols.is_empty() && c_symbols.is_empty() {
        return (cpp_symbols, cpp_tree, "cpp");
    }

    if c_error_nodes < cpp_error_nodes {
        return (c_symbols, c_tree, "c");
    }
    if cpp_error_nodes < c_error_nodes {
        return (cpp_symbols, cpp_tree, "cpp");
    }

    if looks_like_cpp_header(source_bytes) {
        if cpp_symbols.len() >= c_symbols.len() {
            return (cpp_symbols, cpp_tree, "cpp");
        }
    } else {
        return (c_symbols, c_tree, "c");
    }

    if c_symbols.len() > cpp_symbols.len() {
        return (c_symbols, c_tree, "c");
    }

    (cpp_symbols, cpp_tree, "cpp")
}

/// Extracts the innermost identifier name from a C++ declarator node.
pub(crate) fn extract_cpp_name(name_node: Node<'_>, source_bytes: &[u8]) -> Option<String> {
    const WRAPPER_TYPES: &[&str] = &[
        "function_declarator",
        "pointer_declarator",
        "reference_declarator",
        "array_declarator",
        "parenthesized_declarator",
        "attributed_declarator",
        "init_declarator",
    ];

    let mut current = name_node;
    while WRAPPER_TYPES.contains(&current.kind()) {
        if let Some(inner) = current.child_by_field_name("declarator") {
            current = inner;
        } else {
            break;
        }
    }

    if (current.kind() == "qualified_identifier" || current.kind() == "scoped_identifier")
        && let Some(n) = current.child_by_field_name("name")
    {
        let text = node_text(n, source_bytes);
        if !text.is_empty() {
            return Some(text);
        }
    }

    if let Some(name) = find_cpp_name_in_subtree(current, source_bytes) {
        return Some(name);
    }

    let text = node_text(current, source_bytes);
    if text.is_empty() { None } else { Some(text) }
}

/// Finds the outermost enclosing `template_declaration` wrapper if present.
pub(crate) fn nearest_cpp_template_wrapper(node: Node<'_>) -> Option<Node<'_>> {
    let mut current = node;
    let mut wrapper = None;
    while let Some(parent) = current.parent() {
        if parent.kind() == "template_declaration" {
            wrapper = Some(parent);
            current = parent;
        } else {
            break;
        }
    }
    wrapper
}

/// Checks whether a C++ node opens a class, struct, or union scope.
pub(crate) fn is_cpp_type_container(node: Node<'_>) -> bool {
    matches!(
        node.kind(),
        "class_specifier" | "struct_specifier" | "union_specifier"
    )
}

/// Checks whether a C++ `declaration` or `field_declaration` declares a function.
pub(crate) fn is_cpp_function_declaration(node: Node<'_>) -> bool {
    if node.kind() != "declaration" && node.kind() != "field_declaration" {
        return true;
    }
    node.child_by_field_name("declarator")
        .is_some_and(has_function_declarator)
}

/// Extracts the name of a C++ `namespace_definition`.
pub(crate) fn extract_cpp_namespace_name(node: Node<'_>, source_bytes: &[u8]) -> Option<String> {
    if let Some(name_node) = node.child_by_field_name("name") {
        let name = node_text(name_node, source_bytes);
        if !name.is_empty() {
            return Some(name);
        }
    }
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.kind() == "namespace_identifier" || child.kind() == "identifier" {
            let name = node_text(child, source_bytes);
            if !name.is_empty() {
                return Some(name);
            }
        }
    }
    None
}

fn find_cpp_name_in_subtree(node: Node<'_>, source_bytes: &[u8]) -> Option<String> {
    const DIRECT_TYPES: &[&str] = &[
        "identifier",
        "field_identifier",
        "operator_name",
        "destructor_name",
        "type_identifier",
    ];

    if DIRECT_TYPES.contains(&node.kind()) {
        let text = node_text(node, source_bytes);
        return if text.is_empty() { None } else { Some(text) };
    }

    if (node.kind() == "qualified_identifier" || node.kind() == "scoped_identifier")
        && let Some(n) = node.child_by_field_name("name")
    {
        return find_cpp_name_in_subtree(n, source_bytes);
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.is_named()
            && let Some(found) = find_cpp_name_in_subtree(child, source_bytes)
        {
            return Some(found);
        }
    }
    None
}

fn has_function_declarator(node: Node<'_>) -> bool {
    if node.kind() == "function_declarator" || node.kind() == "abstract_function_declarator" {
        return true;
    }
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.is_named() && has_function_declarator(child) {
            return true;
        }
    }
    false
}

fn looks_like_cpp_header(source_bytes: &[u8]) -> bool {
    let text = String::from_utf8_lossy(source_bytes);
    const CPP_MARKERS: &[&str] = &[
        "namespace ",
        "class ",
        "template<",
        "template <",
        "constexpr",
        "noexcept",
        "[[",
        "std::",
        "using ",
        "::",
        "public:",
        "private:",
        "protected:",
        "operator",
        "typename",
    ];
    CPP_MARKERS.iter().any(|marker| text.contains(marker))
}

fn count_error_nodes(node: Node<'_>) -> usize {
    let mut count = usize::from(node.kind() == "ERROR");
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        count += count_error_nodes(child);
    }
    count
}
