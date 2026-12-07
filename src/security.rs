//! Path validation, secret filtering, and binary detection helpers.

use std::env;
use std::fs;
use std::path::Path;

/// Maximum individual source file size indexed by default (500 KiB).
pub const DEFAULT_MAX_FILE_SIZE: u64 = 500 * 1024;

/// Maximum number of source files indexed per repository by default.
pub const DEFAULT_MAX_INDEX_FILES: usize = 10_000;

/// Number of leading bytes inspected when sniffing for binary files.
const BINARY_SNIFF_BYTES: usize = 8192;

/// Known secret file glob patterns excluded from indexing.
const SECRET_PATTERNS: &[&str] = &[
    "*.env",
    ".env",
    ".env.*",
    "*.pem",
    "*.key",
    "*.p12",
    "*.pfx",
    "*.credentials",
    "*.keystore",
    "*.jks",
    "*.token",
    "*secret*",
    "id_rsa",
    "id_rsa.*",
    "id_ed25519",
    "id_ed25519.*",
    "id_dsa",
    "id_ecdsa",
    ".htpasswd",
    ".netrc",
    ".npmrc",
    ".pypirc",
    "credentials.json",
    "service-account*.json",
    "*.secrets",
];

/// Known binary file extensions excluded from indexing.
const BINARY_EXTENSIONS: &[&str] = &[
    ".exe", ".dll", ".so", ".dylib", ".bin", ".out", ".o", ".obj", ".a", ".lib", ".zip", ".tar",
    ".gz", ".bz2", ".xz", ".7z", ".rar", ".png", ".jpg", ".jpeg", ".gif", ".bmp", ".ico", ".svg",
    ".webp", ".tiff", ".tif", ".mp3", ".mp4", ".avi", ".mov", ".mkv", ".wav", ".flac", ".ogg",
    ".webm", ".pdf", ".doc", ".docx", ".xls", ".xlsx", ".ppt", ".pptx", ".pyc", ".pyo", ".class",
    ".wasm", ".db", ".sqlite", ".sqlite3", ".ttf", ".otf", ".woff", ".woff2", ".eot", ".jar",
    ".war", ".ear",
];

/// Checks that `target` canonicalizes inside `root`.
pub fn validate_path(root: &Path, target: &Path) -> bool {
    match (root.canonicalize(), target.canonicalize()) {
        (Ok(resolved_root), Ok(resolved)) => resolved.starts_with(&resolved_root),
        _ => false,
    }
}

/// Checks whether a symlink resolves outside `root`.
pub fn is_symlink_escape(root: &Path, path: &Path) -> bool {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            match (root.canonicalize(), path.canonicalize()) {
                (Ok(resolved_root), Ok(resolved)) => !resolved.starts_with(&resolved_root),
                _ => true,
            }
        }
        _ => false,
    }
}

/// Checks whether a relative file path matches known secret file patterns.
pub fn is_secret_file(file_path: &str) -> bool {
    let name = Path::new(file_path)
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let path_lower = file_path.to_lowercase();

    for pattern in SECRET_PATTERNS {
        if glob_match(pattern, &name) || glob_match(pattern, &path_lower) {
            return true;
        }
    }
    false
}

/// Checks whether a file path ends with a known binary extension.
pub fn is_binary_extension(file_path: &str) -> bool {
    let lower = file_path.to_lowercase();
    BINARY_EXTENSIONS.iter().any(|ext| lower.ends_with(ext))
}

/// Checks whether `data` contains a NUL byte in its first `check_size` bytes.
pub fn is_binary_content(data: &[u8], check_size: usize) -> bool {
    let sample = if data.len() > check_size {
        &data[..check_size]
    } else {
        data
    };
    sample.contains(&0)
}

/// Checks whether a file is binary by extension or NUL-byte sniffing.
pub fn is_binary_file(file_path: &Path) -> bool {
    if is_binary_extension(&file_path.to_string_lossy()) {
        return true;
    }
    match fs::read(file_path) {
        Ok(data) => is_binary_content(&data, BINARY_SNIFF_BYTES),
        Err(_) => true,
    }
}

/// Resolves the maximum indexed file count from argument or environment.
pub fn get_max_index_files(max_files: Option<usize>) -> usize {
    if let Some(mf) = max_files {
        if mf == 0 {
            return DEFAULT_MAX_INDEX_FILES;
        }
        return mf;
    }
    match env::var("MUNCHRS_MAX_INDEX_FILES") {
        Ok(val) => val
            .parse::<usize>()
            .unwrap_or(DEFAULT_MAX_INDEX_FILES)
            .max(1),
        Err(_) => DEFAULT_MAX_INDEX_FILES,
    }
}

fn glob_match(pattern: &str, text: &str) -> bool {
    glob::Pattern::new(pattern)
        .map(|p| p.matches(text))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_secret_file() {
        assert!(is_secret_file(".env"));
        assert!(is_secret_file("config/.env.local"));
        assert!(is_secret_file("id_rsa"));
        assert!(is_secret_file("server.pem"));
        assert!(!is_secret_file("main.py"));
        assert!(!is_secret_file("README.md"));
    }

    #[test]
    fn test_is_binary_extension() {
        assert!(is_binary_extension("image.png"));
        assert!(is_binary_extension("binary.exe"));
        assert!(!is_binary_extension("code.py"));
        assert!(!is_binary_extension("data.json"));
    }

    #[test]
    fn test_is_binary_content() {
        assert!(is_binary_content(b"hello\x00world", BINARY_SNIFF_BYTES));
        assert!(!is_binary_content(b"hello world", BINARY_SNIFF_BYTES));
    }
}
