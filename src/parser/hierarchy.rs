//! Hierarchical nesting of extracted symbols for file outlines.

use super::symbols::Symbol;
use std::collections::HashMap;

/// A node in a file's symbol tree with nested child symbols.
#[derive(Debug, Clone)]
pub struct SymbolNode {
    /// The symbol at this node.
    pub symbol: Symbol,
    /// Nested child symbols (such as methods inside a class or `impl`).
    pub children: Vec<SymbolNode>,
}

/// Builds a hierarchical tree from a flat symbol list, preserving source order.
pub fn build_symbol_tree(symbols: &[Symbol]) -> Vec<SymbolNode> {
    let mut node_map: HashMap<&str, SymbolNode> = HashMap::new();
    let mut order: Vec<&str> = Vec::new();

    for sym in symbols {
        node_map.insert(
            &sym.id,
            SymbolNode {
                symbol: sym.clone(),
                children: Vec::new(),
            },
        );
        order.push(&sym.id);
    }

    let mut child_to_parent: Vec<(String, String)> = Vec::new();
    for sym in symbols {
        if let Some(ref parent_id) = sym.parent
            && node_map.contains_key(parent_id.as_str())
        {
            child_to_parent.push((sym.id.clone(), parent_id.clone()));
        }
    }

    for (child_id, parent_id) in &child_to_parent {
        if let Some(child_node) = node_map.remove(child_id.as_str()) {
            if let Some(parent_node) = node_map.get_mut(parent_id.as_str()) {
                parent_node.children.push(child_node);
            } else {
                node_map.insert(child_id, child_node);
            }
        }
    }

    let mut roots = Vec::new();
    for id in &order {
        if let Some(node) = node_map.remove(*id) {
            roots.push(node);
        }
    }
    roots
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::symbols::make_symbol_id;

    fn make_test_symbol(name: &str, kind: &str, parent: Option<&str>) -> Symbol {
        Symbol {
            id: make_symbol_id("test.py", name, kind),
            file: "test.py".to_string(),
            name: name.to_string(),
            qualified_name: name.to_string(),
            kind: kind.to_string(),
            language: "python".to_string(),
            signature: format!("def {name}()"),
            docstring: String::new(),
            summary: String::new(),
            decorators: Vec::new(),
            keywords: Vec::new(),
            parent: parent.map(String::from),
            line: 1,
            end_line: 5,
            byte_offset: 0,
            byte_length: 100,
            content_hash: String::new(),
        }
    }

    #[test]
    fn test_build_symbol_tree() {
        let class_id = make_symbol_id("test.py", "MyClass", "class");
        let symbols = vec![
            make_test_symbol("MyClass", "class", None),
            make_test_symbol("method", "method", Some(&class_id)),
            make_test_symbol("standalone", "function", None),
        ];

        let tree = build_symbol_tree(&symbols);
        assert_eq!(tree.len(), 2);
        assert_eq!(tree[0].symbol.name, "MyClass");
        assert_eq!(tree[0].children.len(), 1);
        assert_eq!(tree[0].children[0].symbol.name, "method");
        assert_eq!(tree[1].symbol.name, "standalone");
    }
}
