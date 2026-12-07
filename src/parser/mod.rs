//! Tree-sitter parsing, symbol hierarchy, and AST import/reference extraction.

mod beam;
mod cpp;
pub mod extractor;
mod graph;
pub mod hierarchy;
pub mod languages;
pub mod symbols;

pub use extractor::parse_file;
pub use hierarchy::{SymbolNode, build_symbol_tree};
pub use languages::{LANGUAGE_EXTENSIONS, display_language, language_for_path};
pub use symbols::{ImportRef, ParsedFile, ReferenceKind, Symbol, SymbolRef};
