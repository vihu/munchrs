//! Local directory discovery and full/incremental repository indexing.

use crate::error::{Error, Result};
use crate::format::{OutputFormat, render_structured};
use crate::parser::{display_language, language_for_path, parse_file};
use crate::security::{
    DEFAULT_MAX_FILE_SIZE, get_max_index_files, is_binary_file, is_secret_file, is_symlink_escape,
    validate_path,
};
use crate::storage::{FilePayload, IndexStore, file_hash, get_git_head};
use crate::summarizer::summarize_symbols;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

/// Directory component names skipped unconditionally during discovery.
const SKIP_DIR_NAMES: &[&str] = &[
    "node_modules",
    "vendor",
    "venv",
    ".venv",
    "__pycache__",
    "dist",
    "build",
    ".git",
    ".tox",
    ".mypy_cache",
    "target",
    ".gradle",
    "test_data",
    "testdata",
    "fixtures",
    "snapshots",
    "generated",
];

/// File suffix or exact-name patterns skipped during discovery.
const SKIP_FILE_SUFFIXES: &[&str] = &[
    ".min.js",
    ".min.ts",
    ".bundle.js",
    "package-lock.json",
    "yarn.lock",
    "go.sum",
    "Cargo.lock",
];

/// Options controlling directory indexing behavior.
#[derive(Debug, Clone, Default)]
pub struct IndexOptions {
    /// Additional gitignore-style patterns to exclude.
    pub extra_ignore_patterns: Vec<String>,
    /// Whether to follow symbolic links within the root.
    pub follow_symlinks: bool,
    /// Rebuild the entire index instead of updating incrementally.
    pub full_rebuild: bool,
}

#[derive(Debug, Serialize)]
struct IndexSummary {
    repo: String,
    path: String,
    mode: String,
    files: usize,
    symbols: usize,
    changed: usize,
    added: usize,
    deleted: usize,
    no_symbols_files: usize,
    languages: BTreeMap<String, usize>,
    skipped: BTreeMap<String, usize>,
}

/// Returns `true` if `rel_path` matches a skipped directory component or
/// generated file suffix.
pub fn should_skip_path(rel_path: &str) -> bool {
    let normalized = rel_path.replace('\\', "/");
    let segments: Vec<&str> = normalized.split('/').collect();

    // Check directory components only (all segments except the file name).
    if segments.len() > 1
        && segments[..segments.len() - 1]
            .iter()
            .any(|seg| SKIP_DIR_NAMES.contains(seg))
    {
        return true;
    }

    let file_name = segments.last().copied().unwrap_or("");
    SKIP_FILE_SUFFIXES
        .iter()
        .any(|suffix| file_name.ends_with(suffix))
}

/// Discovers indexable source files inside `folder_path`, honoring `.gitignore`,
/// security filters, and file caps.
pub fn discover_local_files(
    folder_path: &Path,
    max_files: Option<usize>,
    max_size: u64,
    extra_ignore_patterns: &[String],
    follow_symlinks: bool,
) -> (Vec<PathBuf>, BTreeMap<String, usize>) {
    let max_files = get_max_index_files(max_files);
    let mut files = Vec::new();
    let root = folder_path
        .canonicalize()
        .unwrap_or_else(|_| folder_path.to_path_buf());

    let mut skip_counts: BTreeMap<String, usize> = BTreeMap::new();

    let extra_gitignore = if extra_ignore_patterns.is_empty() {
        None
    } else {
        let mut builder = ignore::gitignore::GitignoreBuilder::new(&root);
        for pattern in extra_ignore_patterns {
            let _ = builder.add_line(None, pattern);
        }
        builder.build().ok()
    };

    let walker = ignore::WalkBuilder::new(&root)
        .follow_links(follow_symlinks)
        .hidden(false)
        .ignore(false)
        .require_git(false)
        .build()
        .filter_map(std::result::Result::ok);

    for entry in walker {
        let file_path = entry.path().to_path_buf();
        if !file_path.is_file() {
            continue;
        }

        let is_symlink = file_path
            .symlink_metadata()
            .is_ok_and(|m| m.file_type().is_symlink());

        if !follow_symlinks && is_symlink {
            *skip_counts.entry("symlink".into()).or_insert(0) += 1;
            continue;
        }
        if is_symlink && is_symlink_escape(&root, &file_path) {
            *skip_counts.entry("symlink_escape".into()).or_insert(0) += 1;
            continue;
        }
        if !validate_path(&root, &file_path) {
            *skip_counts.entry("path_traversal".into()).or_insert(0) += 1;
            continue;
        }

        let Ok(rel_buf) = file_path.strip_prefix(&root) else {
            *skip_counts.entry("path_traversal".into()).or_insert(0) += 1;
            continue;
        };
        let rel_path = rel_buf.to_string_lossy().replace('\\', "/");

        if should_skip_path(&rel_path) {
            *skip_counts.entry("skip_pattern".into()).or_insert(0) += 1;
            continue;
        }

        if let Some(ref egi) = extra_gitignore
            && egi
                .matched_path_or_any_parents(&file_path, false)
                .is_ignore()
        {
            *skip_counts.entry("extra_ignore".into()).or_insert(0) += 1;
            continue;
        }

        if is_secret_file(&rel_path) {
            *skip_counts.entry("secret".into()).or_insert(0) += 1;
            continue;
        }

        if language_for_path(&file_path).is_none() {
            *skip_counts.entry("wrong_extension".into()).or_insert(0) += 1;
            continue;
        }

        match fs::metadata(&file_path) {
            Ok(meta) if meta.len() > max_size => {
                *skip_counts.entry("too_large".into()).or_insert(0) += 1;
                continue;
            }
            Err(_) => {
                *skip_counts.entry("unreadable".into()).or_insert(0) += 1;
                continue;
            }
            Ok(_) => {}
        }

        if is_binary_file(&file_path) {
            *skip_counts.entry("binary".into()).or_insert(0) += 1;
            continue;
        }

        files.push(file_path);
    }

    if files.len() > max_files {
        *skip_counts.entry("file_limit".into()).or_insert(0) = files.len() - max_files;
        let priority_dirs = ["src/", "lib/", "pkg/", "cmd/", "internal/"];

        files.sort_by(|a, b| {
            let rel_a = a
                .strip_prefix(&root)
                .unwrap_or(a)
                .to_string_lossy()
                .replace('\\', "/");
            let rel_b = b
                .strip_prefix(&root)
                .unwrap_or(b)
                .to_string_lossy()
                .replace('\\', "/");

            let pri_a = priority_dirs
                .iter()
                .position(|p| rel_a.starts_with(p))
                .unwrap_or(priority_dirs.len());
            let pri_b = priority_dirs
                .iter()
                .position(|p| rel_b.starts_with(p))
                .unwrap_or(priority_dirs.len());

            pri_a
                .cmp(&pri_b)
                .then_with(|| rel_a.matches('/').count().cmp(&rel_b.matches('/').count()))
                .then_with(|| rel_a.cmp(&rel_b))
        });
        files.truncate(max_files);
    }

    (files, skip_counts)
}

/// Indexes a local directory into the SQLite store (incremental by default).
///
/// # Errors
///
/// Returns [`Error::InvalidPath`] if the directory does not exist or contains
/// no supported source files, or [`Error::Storage`] on SQLite failures.
pub fn index_folder(
    path: &str,
    options: &IndexOptions,
    store: &IndexStore,
    format: OutputFormat,
) -> Result<String> {
    let expanded = PathBuf::from(shellexpand::tilde(path).as_ref());
    let folder_path = expanded
        .canonicalize()
        .map_err(|_| Error::InvalidPath(format!("folder not found: {path}")))?;

    if !folder_path.is_dir() {
        return Err(Error::InvalidPath(format!(
            "path is not a directory: {path}"
        )));
    }

    let max_files = get_max_index_files(None);
    let (source_files, skip_counts) = discover_local_files(
        &folder_path,
        Some(max_files),
        DEFAULT_MAX_FILE_SIZE,
        &options.extra_ignore_patterns,
        options.follow_symlinks,
    );

    if source_files.is_empty() {
        return Err(Error::InvalidInput(format!(
            "no supported source files found in {}",
            folder_path.display()
        )));
    }

    let repo_id = IndexStore::repo_id_for_path(&folder_path);
    let repo_name = folder_path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "repo".to_string());
    let git_head = get_git_head(&folder_path).unwrap_or_default();

    let mut current_files: HashMap<String, (String, &'static str, String)> = HashMap::new();
    for file_path in &source_files {
        if !validate_path(&folder_path, file_path) {
            continue;
        }
        let Ok(content) = fs::read_to_string(file_path) else {
            continue;
        };
        let Ok(rel_buf) = file_path.strip_prefix(&folder_path) else {
            continue;
        };
        let Some(lang_key) = language_for_path(file_path) else {
            continue;
        };
        let rel = rel_buf.to_string_lossy().replace('\\', "/");
        let hash = file_hash(&content);
        current_files.insert(rel, (content, lang_key, hash));
    }

    // Incremental path when DB exists and `--full` was not requested.
    if !options.full_rebuild
        && let Ok(mut db) = store.open(&repo_id)
    {
        let old_hashes = db.file_hashes()?;
        let old_set: HashSet<&String> = old_hashes.keys().collect();
        let new_set: HashSet<&String> = current_files.keys().collect();

        let added: Vec<String> = new_set.difference(&old_set).map(|s| (*s).clone()).collect();
        let deleted: Vec<String> = old_set.difference(&new_set).map(|s| (*s).clone()).collect();
        let changed: Vec<String> = old_set
            .intersection(&new_set)
            .filter(|fp| old_hashes[**fp] != current_files[**fp].2)
            .map(|s| (*s).clone())
            .collect();

        let mut upserts = Vec::new();
        let mut no_symbols_files = 0usize;
        for rel in changed.iter().chain(added.iter()) {
            if let Some((content, lang_key, hash)) = current_files.get(rel) {
                let payload = build_file_payload(rel, content, lang_key, hash);
                if payload.symbols.is_empty() {
                    no_symbols_files += 1;
                }
                upserts.push(payload);
            }
        }

        let meta = if upserts.is_empty() && deleted.is_empty() {
            db.touch_sync_epoch(chrono::Utc::now().timestamp(), &git_head)?;
            db.load_meta()?
        } else {
            db.apply_incremental(&upserts, &deleted, &git_head)?
        };

        let summary = IndexSummary {
            repo: meta.repo_id,
            path: meta.folder_path,
            mode: "incremental".to_string(),
            files: meta.file_count,
            symbols: meta.symbol_count,
            changed: changed.len(),
            added: added.len(),
            deleted: deleted.len(),
            no_symbols_files,
            languages: meta.languages,
            skipped: skip_counts,
        };
        return render_index_summary(&summary, format);
    }

    // Full rebuild path.
    let mut payloads = Vec::with_capacity(current_files.len());
    let mut no_symbols_files = 0usize;
    for (rel, (content, lang_key, hash)) in &current_files {
        let payload = build_file_payload(rel, content, lang_key, hash);
        if payload.symbols.is_empty() {
            no_symbols_files += 1;
        }
        payloads.push(payload);
    }

    let mut db = store.open_or_create(&repo_id)?;
    let meta = db.replace_all(
        &repo_id,
        &repo_name,
        &folder_path.to_string_lossy(),
        &git_head,
        &payloads,
    )?;

    let summary = IndexSummary {
        repo: meta.repo_id,
        path: meta.folder_path,
        mode: "full".to_string(),
        files: meta.file_count,
        symbols: meta.symbol_count,
        changed: 0,
        added: meta.file_count,
        deleted: 0,
        no_symbols_files,
        languages: meta.languages,
        skipped: skip_counts,
    };
    render_index_summary(&summary, format)
}

fn build_file_payload(rel: &str, content: &str, lang_key: &str, hash: &str) -> FilePayload {
    let mut parsed = parse_file(content, rel, lang_key);
    summarize_symbols(&mut parsed.symbols);
    let language = parsed.symbols.first().map_or_else(
        || display_language(lang_key).to_string(),
        |s| s.language.clone(),
    );
    FilePayload {
        path: rel.to_string(),
        language,
        content_hash: hash.to_string(),
        symbols: parsed.symbols,
        imports: parsed.imports,
        imports_text: parsed.imports_text,
        references: parsed.references,
    }
}

fn render_index_summary(summary: &IndexSummary, format: OutputFormat) -> Result<String> {
    render_structured(summary, format, || {
        let langs = summary
            .languages
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "repo: {}\npath: {}\nmode: {}\nfiles: {} | symbols: {}\nchanged: {} | added: {} | deleted: {}\nlanguages: {langs}",
            summary.repo,
            summary.path,
            summary.mode,
            summary.files,
            summary.symbols,
            summary.changed,
            summary.added,
            summary.deleted,
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_should_skip_path_segment_aware() {
        assert!(should_skip_path("build/output.js"));
        assert!(should_skip_path("sub/node_modules/pkg/index.js"));
        assert!(should_skip_path("dist/app.min.js"));
        assert!(!should_skip_path("src/rebuild/runner.rs"));
        assert!(!should_skip_path("src/proto/codec.rs"));
        assert!(!should_skip_path("src/migrations/init.rs"));
    }
}
