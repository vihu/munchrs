//! Language specifications and file extension mappings for tree-sitter parsing.

use std::collections::HashMap;
use std::path::Path;
use std::sync::LazyLock;

/// Declarative AST extraction specification for a supported language.
#[derive(Debug, Clone)]
pub struct LanguageSpec {
    /// Tree-sitter grammar key used by the parser factory.
    pub ts_language: &'static str,
    /// Node kinds that represent extractable symbols (`node_kind -> kind`).
    pub symbol_node_types: HashMap<&'static str, &'static str>,
    /// Child field name holding the symbol name (`node_kind -> field`).
    pub name_fields: HashMap<&'static str, &'static str>,
    /// Docstring extraction strategy (`next_sibling_string`, `preceding_comment`,
    /// or `elixir_attribute`).
    pub docstring_strategy: &'static str,
    /// Optional decorator or attribute node kind.
    pub decorator_node_type: Option<&'static str>,
    /// Node kinds eligible for top-level constant extraction.
    pub constant_patterns: Vec<&'static str>,
    /// Whether decorators appear as direct children rather than preceding siblings.
    pub decorator_from_children: bool,
}

fn hm(pairs: &[(&'static str, &'static str)]) -> HashMap<&'static str, &'static str> {
    pairs.iter().copied().collect()
}

fn python_spec() -> LanguageSpec {
    LanguageSpec {
        ts_language: "python",
        symbol_node_types: hm(&[
            ("function_definition", "function"),
            ("class_definition", "class"),
        ]),
        name_fields: hm(&[
            ("function_definition", "name"),
            ("class_definition", "name"),
        ]),
        docstring_strategy: "next_sibling_string",
        decorator_node_type: Some("decorator"),
        constant_patterns: vec!["assignment"],
        decorator_from_children: false,
    }
}

fn javascript_spec() -> LanguageSpec {
    LanguageSpec {
        ts_language: "javascript",
        symbol_node_types: hm(&[
            ("function_declaration", "function"),
            ("class_declaration", "class"),
            ("method_definition", "method"),
            ("generator_function_declaration", "function"),
        ]),
        name_fields: hm(&[
            ("function_declaration", "name"),
            ("class_declaration", "name"),
            ("method_definition", "name"),
            ("generator_function_declaration", "name"),
        ]),
        docstring_strategy: "preceding_comment",
        decorator_node_type: None,
        constant_patterns: vec!["lexical_declaration"],
        decorator_from_children: false,
    }
}

fn typescript_spec(ts_language: &'static str) -> LanguageSpec {
    LanguageSpec {
        ts_language,
        symbol_node_types: hm(&[
            ("function_declaration", "function"),
            ("class_declaration", "class"),
            ("method_definition", "method"),
            ("interface_declaration", "type"),
            ("type_alias_declaration", "type"),
            ("enum_declaration", "type"),
        ]),
        name_fields: hm(&[
            ("function_declaration", "name"),
            ("class_declaration", "name"),
            ("method_definition", "name"),
            ("interface_declaration", "name"),
            ("type_alias_declaration", "name"),
            ("enum_declaration", "name"),
        ]),
        docstring_strategy: "preceding_comment",
        decorator_node_type: Some("decorator"),
        constant_patterns: vec!["lexical_declaration"],
        decorator_from_children: false,
    }
}

fn go_spec() -> LanguageSpec {
    LanguageSpec {
        ts_language: "go",
        symbol_node_types: hm(&[
            ("function_declaration", "function"),
            ("method_declaration", "method"),
            ("type_declaration", "type"),
        ]),
        name_fields: hm(&[
            ("function_declaration", "name"),
            ("method_declaration", "name"),
            ("type_declaration", "name"),
        ]),
        docstring_strategy: "preceding_comment",
        decorator_node_type: None,
        constant_patterns: vec!["const_declaration"],
        decorator_from_children: false,
    }
}

fn rust_spec() -> LanguageSpec {
    LanguageSpec {
        ts_language: "rust",
        symbol_node_types: hm(&[
            ("function_item", "function"),
            ("struct_item", "type"),
            ("enum_item", "type"),
            ("trait_item", "type"),
            ("impl_item", "class"),
            ("type_item", "type"),
        ]),
        name_fields: hm(&[
            ("function_item", "name"),
            ("struct_item", "name"),
            ("enum_item", "name"),
            ("trait_item", "name"),
            ("type_item", "name"),
        ]),
        docstring_strategy: "preceding_comment",
        decorator_node_type: Some("attribute_item"),
        constant_patterns: vec!["const_item", "static_item"],
        decorator_from_children: false,
    }
}

fn java_spec() -> LanguageSpec {
    LanguageSpec {
        ts_language: "java",
        symbol_node_types: hm(&[
            ("method_declaration", "method"),
            ("constructor_declaration", "method"),
            ("class_declaration", "class"),
            ("interface_declaration", "type"),
            ("enum_declaration", "type"),
        ]),
        name_fields: hm(&[
            ("method_declaration", "name"),
            ("constructor_declaration", "name"),
            ("class_declaration", "name"),
            ("interface_declaration", "name"),
            ("enum_declaration", "name"),
        ]),
        docstring_strategy: "preceding_comment",
        decorator_node_type: Some("marker_annotation"),
        constant_patterns: vec!["field_declaration"],
        decorator_from_children: false,
    }
}

fn php_spec() -> LanguageSpec {
    LanguageSpec {
        ts_language: "php",
        symbol_node_types: hm(&[
            ("function_definition", "function"),
            ("class_declaration", "class"),
            ("method_declaration", "method"),
            ("interface_declaration", "type"),
            ("trait_declaration", "type"),
            ("enum_declaration", "type"),
        ]),
        name_fields: hm(&[
            ("function_definition", "name"),
            ("class_declaration", "name"),
            ("method_declaration", "name"),
            ("interface_declaration", "name"),
            ("trait_declaration", "name"),
            ("enum_declaration", "name"),
        ]),
        docstring_strategy: "preceding_comment",
        decorator_node_type: Some("attribute"),
        constant_patterns: vec!["const_declaration"],
        decorator_from_children: false,
    }
}

fn dart_spec() -> LanguageSpec {
    LanguageSpec {
        ts_language: "dart",
        symbol_node_types: hm(&[
            ("function_signature", "function"),
            ("class_definition", "class"),
            ("mixin_declaration", "class"),
            ("enum_declaration", "type"),
            ("extension_declaration", "class"),
            ("method_signature", "method"),
            ("type_alias", "type"),
        ]),
        name_fields: hm(&[
            ("function_signature", "name"),
            ("class_definition", "name"),
            ("enum_declaration", "name"),
            ("extension_declaration", "name"),
        ]),
        docstring_strategy: "preceding_comment",
        decorator_node_type: Some("annotation"),
        constant_patterns: vec![],
        decorator_from_children: false,
    }
}

fn csharp_spec() -> LanguageSpec {
    LanguageSpec {
        ts_language: "csharp",
        symbol_node_types: hm(&[
            ("class_declaration", "class"),
            ("record_declaration", "class"),
            ("interface_declaration", "type"),
            ("enum_declaration", "type"),
            ("struct_declaration", "type"),
            ("delegate_declaration", "type"),
            ("method_declaration", "method"),
            ("constructor_declaration", "method"),
        ]),
        name_fields: hm(&[
            ("class_declaration", "name"),
            ("record_declaration", "name"),
            ("interface_declaration", "name"),
            ("enum_declaration", "name"),
            ("struct_declaration", "name"),
            ("delegate_declaration", "name"),
            ("method_declaration", "name"),
            ("constructor_declaration", "name"),
        ]),
        docstring_strategy: "preceding_comment",
        decorator_node_type: Some("attribute_list"),
        constant_patterns: vec![],
        decorator_from_children: true,
    }
}

fn c_spec() -> LanguageSpec {
    LanguageSpec {
        ts_language: "c",
        symbol_node_types: hm(&[
            ("function_definition", "function"),
            ("struct_specifier", "type"),
            ("enum_specifier", "type"),
            ("union_specifier", "type"),
            ("type_definition", "type"),
        ]),
        name_fields: hm(&[
            ("function_definition", "declarator"),
            ("struct_specifier", "name"),
            ("enum_specifier", "name"),
            ("union_specifier", "name"),
            ("type_definition", "declarator"),
        ]),
        docstring_strategy: "preceding_comment",
        decorator_node_type: None,
        constant_patterns: vec!["preproc_def"],
        decorator_from_children: false,
    }
}

fn swift_spec() -> LanguageSpec {
    LanguageSpec {
        ts_language: "swift",
        symbol_node_types: hm(&[
            ("function_declaration", "function"),
            ("class_declaration", "class"),
            ("protocol_declaration", "type"),
            ("init_declaration", "method"),
        ]),
        name_fields: hm(&[
            ("function_declaration", "name"),
            ("class_declaration", "name"),
            ("protocol_declaration", "name"),
            ("init_declaration", "name"),
        ]),
        docstring_strategy: "preceding_comment",
        decorator_node_type: None,
        constant_patterns: vec!["property_declaration"],
        decorator_from_children: false,
    }
}

fn cpp_spec() -> LanguageSpec {
    LanguageSpec {
        ts_language: "cpp",
        symbol_node_types: hm(&[
            ("class_specifier", "class"),
            ("struct_specifier", "type"),
            ("union_specifier", "type"),
            ("enum_specifier", "type"),
            ("type_definition", "type"),
            ("alias_declaration", "type"),
            ("function_definition", "function"),
            ("declaration", "function"),
            ("field_declaration", "function"),
        ]),
        name_fields: hm(&[
            ("class_specifier", "name"),
            ("struct_specifier", "name"),
            ("union_specifier", "name"),
            ("enum_specifier", "name"),
            ("type_definition", "declarator"),
            ("alias_declaration", "name"),
            ("function_definition", "declarator"),
            ("declaration", "declarator"),
            ("field_declaration", "declarator"),
        ]),
        docstring_strategy: "preceding_comment",
        decorator_node_type: None,
        constant_patterns: vec!["preproc_def"],
        decorator_from_children: false,
    }
}

fn erlang_spec() -> LanguageSpec {
    LanguageSpec {
        ts_language: "erlang",
        symbol_node_types: hm(&[
            ("fun_decl", "function"),
            ("type_alias", "type"),
            ("opaque", "type"),
            ("record_decl", "type"),
        ]),
        name_fields: HashMap::new(),
        docstring_strategy: "preceding_comment",
        decorator_node_type: None,
        constant_patterns: vec![],
        decorator_from_children: false,
    }
}

fn elixir_stub_spec() -> LanguageSpec {
    LanguageSpec {
        ts_language: "elixir",
        symbol_node_types: HashMap::new(),
        name_fields: HashMap::new(),
        docstring_strategy: "elixir_attribute",
        decorator_node_type: None,
        constant_patterns: vec![],
        decorator_from_children: false,
    }
}

/// Lowercase file extension to canonical language mapping.
pub static LANGUAGE_EXTENSIONS: LazyLock<HashMap<&'static str, &'static str>> =
    LazyLock::new(|| {
        HashMap::from([
            (".py", "python"),
            (".js", "javascript"),
            (".jsx", "javascript"),
            (".mjs", "javascript"),
            (".cjs", "javascript"),
            (".ts", "typescript"),
            (".mts", "typescript"),
            (".cts", "typescript"),
            (".tsx", "tsx"),
            (".go", "go"),
            (".rs", "rust"),
            (".java", "java"),
            (".php", "php"),
            (".dart", "dart"),
            (".cs", "csharp"),
            (".c", "c"),
            (".h", "cpp"),
            (".cpp", "cpp"),
            (".cc", "cpp"),
            (".cxx", "cpp"),
            (".hpp", "cpp"),
            (".hh", "cpp"),
            (".hxx", "cpp"),
            (".swift", "swift"),
            (".ex", "elixir"),
            (".exs", "elixir"),
            (".erl", "erlang"),
            (".hrl", "erlang"),
        ])
    });

/// Registry mapping canonical language keys to their extraction specs.
pub static LANGUAGE_REGISTRY: LazyLock<HashMap<&'static str, LanguageSpec>> = LazyLock::new(|| {
    HashMap::from([
        ("python", python_spec()),
        ("javascript", javascript_spec()),
        ("typescript", typescript_spec("typescript")),
        ("tsx", typescript_spec("tsx")),
        ("go", go_spec()),
        ("rust", rust_spec()),
        ("java", java_spec()),
        ("php", php_spec()),
        ("dart", dart_spec()),
        ("csharp", csharp_spec()),
        ("c", c_spec()),
        ("swift", swift_spec()),
        ("cpp", cpp_spec()),
        ("erlang", erlang_spec()),
        ("elixir", elixir_stub_spec()),
    ])
});

/// Resolves the canonical language name for a file path, case-insensitively.
pub fn language_for_path(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_string_lossy().to_lowercase();
    let dotted = format!(".{ext}");
    LANGUAGE_EXTENSIONS.get(dotted.as_str()).copied()
}

/// Normalizes a grammar key to its display language label (`tsx` -> `typescript`).
pub fn display_language(language: &str) -> &'static str {
    match language {
        "tsx" => "typescript",
        "python" => "python",
        "javascript" => "javascript",
        "typescript" => "typescript",
        "go" => "go",
        "rust" => "rust",
        "java" => "java",
        "php" => "php",
        "dart" => "dart",
        "csharp" => "csharp",
        "c" => "c",
        "cpp" => "cpp",
        "swift" => "swift",
        "elixir" => "elixir",
        "erlang" => "erlang",
        _ => "unknown",
    }
}
