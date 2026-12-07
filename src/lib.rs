//! Token-efficient codebase indexing and symbol retrieval library for AI
//! agents.
//!
//! `munchrs` parses repositories using tree-sitter AST grammars, stores symbol,
//! import, and call/reference indexes in per-repository SQLite WAL databases
//! with FTS5/BM25 search, and emits spec-compliant TOON v4.4, JSON, or plain
//! text output.

#![deny(unsafe_code, missing_docs, rustdoc::broken_intra_doc_links)]

pub mod cli;
pub mod error;
pub mod format;
pub mod parser;
pub mod security;
pub mod storage;
pub mod summarizer;
pub mod tools;

pub use error::{Error, Result};
