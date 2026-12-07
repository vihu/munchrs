//! Core symbol, import, and reference data structures.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// A code symbol extracted from source via tree-sitter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Symbol {
    /// Unique identifier (`file_path::QualifiedName#kind`).
    pub id: String,
    /// Relative source file path within the repository.
    pub file: String,
    /// Short symbol name (for example `login`).
    pub name: String,
    /// Qualified symbol name (for example `MyClass.login`).
    pub qualified_name: String,
    /// Symbol kind (`function`, `class`, `method`, `constant`, or `type`).
    pub kind: String,
    /// Source language name (for example `rust` or `typescript`).
    pub language: String,
    /// Full signature header line(s).
    pub signature: String,
    /// Extracted docstring or leading doc comment.
    #[serde(default)]
    pub docstring: String,
    /// Single-line summary derived from docstring or signature.
    #[serde(default)]
    pub summary: String,
    /// Decorators or attributes attached to the symbol.
    #[serde(default)]
    pub decorators: Vec<String>,
    /// Extracted search keywords.
    #[serde(default)]
    pub keywords: Vec<String>,
    /// Parent symbol ID when nested inside a container.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// 1-indexed start line number.
    #[serde(default)]
    pub line: usize,
    /// 1-indexed end line number.
    #[serde(default)]
    pub end_line: usize,
    /// Start byte offset in the raw source file.
    #[serde(default)]
    pub byte_offset: usize,
    /// Byte length of the symbol source span.
    #[serde(default)]
    pub byte_length: usize,
    /// SHA-256 hex digest of the symbol source bytes for drift detection.
    #[serde(default)]
    pub content_hash: String,
}

/// An import or module dependency extracted from a source file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportRef {
    /// Normalized imported module or path target.
    pub target: String,
    /// Raw import statement text from the source file.
    pub raw: String,
    /// 1-indexed line number of the import statement.
    pub line: usize,
}

/// Kind of symbol reference discovered in source code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReferenceKind {
    /// Function or method invocation.
    Call,
    /// Non-call identifier or type reference.
    Ref,
}

impl ReferenceKind {
    /// Returns the canonical lowercase string label.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Call => "call",
            Self::Ref => "ref",
        }
    }
}

/// A symbol call or reference occurrence extracted from a file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SymbolRef {
    /// Enclosing symbol ID if the reference appears inside a symbol body.
    pub caller_symbol_id: Option<String>,
    /// Referenced or called identifier name.
    pub target_name: String,
    /// Whether the reference is a call site or identifier reference.
    pub kind: ReferenceKind,
    /// 1-indexed line number of the occurrence.
    pub line: usize,
}

/// Result of parsing a single source file.
#[derive(Debug, Clone, Default)]
pub struct ParsedFile {
    /// Extracted symbols in source order.
    pub symbols: Vec<Symbol>,
    /// Extracted import statements and normalized targets.
    pub imports: Vec<ImportRef>,
    /// Extracted call sites and identifier references.
    pub references: Vec<SymbolRef>,
    /// Combined import header block for `--bundle` context retrieval.
    pub imports_text: String,
}

/// Generates a unique symbol ID in `{file_path}::{qualified_name}#{kind}` form.
pub fn make_symbol_id(file_path: &str, qualified_name: &str, kind: &str) -> String {
    if kind.is_empty() {
        format!("{file_path}::{qualified_name}")
    } else {
        format!("{file_path}::{qualified_name}#{kind}")
    }
}

/// Computes the lowercase hex SHA-256 hash of raw symbol source bytes.
pub fn compute_content_hash(source_bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(source_bytes);
    format!("{:x}", hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_make_symbol_id_with_kind() {
        assert_eq!(
            make_symbol_id("src/main.py", "MyClass.login", "method"),
            "src/main.py::MyClass.login#method"
        );
    }

    #[test]
    fn test_make_symbol_id_without_kind() {
        assert_eq!(
            make_symbol_id("src/main.py", "MyClass", ""),
            "src/main.py::MyClass"
        );
    }

    #[test]
    fn test_compute_content_hash() {
        let hash = compute_content_hash(b"def hello(): pass");
        assert_eq!(hash.len(), 64);
        assert_eq!(hash, compute_content_hash(b"def hello(): pass"));
        assert_ne!(hash, compute_content_hash(b"def world(): pass"));
    }
}
