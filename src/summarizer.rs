//! Deterministic symbol summarization from docstrings and signatures.

use crate::parser::Symbol;

/// Maximum character length for extracted summaries and signature fallbacks.
const MAX_SUMMARY_CHARS: usize = 120;

/// Truncates `text` to at most `max_chars` Unicode scalar values.
pub fn truncate_chars(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
}

/// Extracts the first sentence from a docstring, truncated safely on UTF-8
/// boundaries.
pub fn extract_summary_from_docstring(docstring: &str) -> String {
    if docstring.is_empty() {
        return String::new();
    }
    let first_line = docstring.trim().lines().next().unwrap_or("").trim();
    let sentence = match first_line.find('.') {
        Some(dot_pos) => &first_line[..=dot_pos],
        None => first_line,
    };
    truncate_chars(sentence, MAX_SUMMARY_CHARS)
}

/// Generates a fallback summary from a symbol's kind, name, and signature.
pub fn signature_fallback(symbol: &Symbol) -> String {
    match symbol.kind.as_str() {
        "class" => format!("Class {}", symbol.name),
        "constant" => format!("Constant {}", symbol.name),
        "type" => format!("Type definition {}", symbol.name),
        _ => {
            if symbol.signature.is_empty() {
                format!("{} {}", symbol.kind, symbol.name)
            } else {
                truncate_chars(&symbol.signature, MAX_SUMMARY_CHARS)
            }
        }
    }
}

/// Populates missing summaries using docstrings first, then signature fallback.
pub fn summarize_symbols(symbols: &mut [Symbol]) {
    for sym in symbols.iter_mut() {
        if !sym.summary.is_empty() {
            continue;
        }
        if !sym.docstring.is_empty() {
            sym.summary = extract_summary_from_docstring(&sym.docstring);
        }
        if sym.summary.is_empty() {
            sym.summary = signature_fallback(sym);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_summary_from_docstring() {
        assert_eq!(
            extract_summary_from_docstring("Check if a file is binary. Uses multiple heuristics."),
            "Check if a file is binary."
        );
        assert_eq!(
            extract_summary_from_docstring("Simple one-liner"),
            "Simple one-liner"
        );
        assert_eq!(extract_summary_from_docstring(""), "");
    }

    #[test]
    fn test_truncate_utf8_boundaries() {
        let multi_byte = "é".repeat(150);
        let summary = extract_summary_from_docstring(&multi_byte);
        assert_eq!(summary.chars().count(), MAX_SUMMARY_CHARS);

        let mixed = format!("{}日本語テスト", "a".repeat(118));
        let truncated = extract_summary_from_docstring(&mixed);
        assert_eq!(truncated.chars().count(), MAX_SUMMARY_CHARS);
    }
}
