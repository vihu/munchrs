//! SQLite WAL index storage with FTS5/BM25 symbol search and graph tables.

use crate::error::{Error, Result};
use crate::parser::{ImportRef, Symbol, SymbolRef};
use chrono::Utc;
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

/// Current SQLite schema version.
pub const SCHEMA_VERSION: u32 = 1;

/// Metadata summarizing an indexed repository.
#[derive(Debug, Clone, Serialize)]
pub struct RepoMeta {
    /// Collision-free repository ID (`<slug>-<hash8>`).
    pub repo_id: String,
    /// Human-readable directory name.
    pub name: String,
    /// Canonical absolute path to the repository root on disk.
    pub folder_path: String,
    /// RFC 3339 timestamp of the last index or sync operation.
    pub indexed_at: String,
    /// Git `HEAD` commit hash at index time (empty for non-git folders).
    pub git_head: String,
    /// Unix epoch seconds of the last git staleness check.
    pub last_sync_epoch: i64,
    /// Total indexed files.
    pub file_count: usize,
    /// Total extracted symbols.
    pub symbol_count: usize,
    /// File counts grouped by language.
    pub languages: BTreeMap<String, usize>,
}

/// Summary row for an indexed file.
#[derive(Debug, Clone, Serialize)]
pub struct IndexedFile {
    /// Relative forward-slash path inside the repository.
    pub path: String,
    /// Canonical display language.
    pub language: String,
    /// SHA-256 hex digest of file contents.
    pub content_hash: String,
    /// Number of extracted symbols in this file.
    pub symbol_count: usize,
}

/// Parsed file data ready to persist into SQLite.
#[derive(Debug, Clone)]
pub struct FilePayload {
    /// Relative path inside the repository.
    pub path: String,
    /// Display language label.
    pub language: String,
    /// SHA-256 hex digest of file contents.
    pub content_hash: String,
    /// Extracted symbols with summaries populated.
    pub symbols: Vec<Symbol>,
    /// Extracted imports.
    pub imports: Vec<ImportRef>,
    /// Raw import block for `--bundle`.
    pub imports_text: String,
    /// Extracted calls and references.
    pub references: Vec<SymbolRef>,
}

/// Symbol search hit with relevance score.
#[derive(Debug, Clone, Serialize)]
pub struct ScoredSymbol {
    /// Symbol ID.
    pub id: String,
    /// Symbol kind.
    pub kind: String,
    /// Short symbol name.
    pub name: String,
    /// Relative file path.
    pub file: String,
    /// 1-indexed start line.
    pub line: usize,
    /// Signature header.
    pub signature: String,
    /// Combined BM25/exact relevance score (higher is better).
    pub score: i64,
}

/// File import edge returned by `importers`.
#[derive(Debug, Clone, Serialize)]
pub struct ImporterMatch {
    /// File containing the import statement.
    pub file: String,
    /// 1-indexed line number of the import.
    pub line: usize,
    /// Matched normalized import target.
    pub target: String,
    /// Raw import statement text.
    pub raw: String,
}

/// Symbol reference or call site returned by `refs` and `callers`.
#[derive(Debug, Clone, Serialize)]
pub struct ReferenceMatch {
    /// File where the reference occurs.
    pub file: String,
    /// 1-indexed line number.
    pub line: usize,
    /// Enclosing caller symbol ID, if inside a symbol body.
    pub caller: String,
    /// Referenced identifier name.
    pub target: String,
    /// Reference kind (`call` or `ref`).
    pub kind: String,
}

/// Per-file grouped summary of symbol references or call sites.
#[derive(Debug, Clone, Serialize)]
pub struct ReferenceFileSummary {
    /// File containing the references.
    pub file: String,
    /// Total matching occurrences in this file.
    pub count: usize,
    /// Comma-separated sorted line numbers in this file.
    pub lines: String,
    /// Comma-separated unique enclosing caller names in this file.
    pub callers: String,
}

/// Manages per-repository SQLite WAL databases under `~/.munchrs/repos/`.
#[derive(Debug, Clone)]
pub struct IndexStore {
    base_path: PathBuf,
}

/// Open SQLite WAL handle for a single indexed repository.
pub struct RepoDb {
    conn: Connection,
}

impl IndexStore {
    /// Opens or initializes an index store at `base_path` (defaults to
    /// `~/.munchrs`).
    pub fn new(base_path: Option<&Path>) -> Self {
        let path = match base_path {
            Some(p) => p.to_path_buf(),
            None => dirs::home_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join(".munchrs"),
        };
        let _ = fs::create_dir_all(path.join("repos"));
        Self { base_path: path }
    }

    /// Returns the root directory of the store.
    pub fn base_path(&self) -> &Path {
        &self.base_path
    }

    /// Computes a collision-free repository ID (`<slug>-<hash8>`) from a
    /// canonical folder path.
    pub fn repo_id_for_path(canonical_path: &Path) -> String {
        let dir_name = canonical_path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "repo".to_string());
        let slug: String = dir_name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                    c
                } else {
                    '-'
                }
            })
            .collect();
        let slug = if slug.is_empty() || slug == "." || slug == ".." {
            "repo".to_string()
        } else {
            slug
        };

        let mut hasher = Sha256::new();
        hasher.update(canonical_path.to_string_lossy().as_bytes());
        let digest = format!("{:x}", hasher.finalize());
        format!("{slug}-{}", &digest[..8])
    }

    /// Validates that a repository ID contains only safe filename characters.
    pub fn validate_repo_id(repo_id: &str) -> Result<&str> {
        if repo_id.is_empty()
            || repo_id == "."
            || repo_id == ".."
            || !repo_id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        {
            return Err(Error::InvalidInput(format!("invalid repo id: {repo_id}")));
        }
        Ok(repo_id)
    }

    /// Returns the SQLite database path for `repo_id`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidInput`] if `repo_id` contains unsafe characters.
    pub fn db_path(&self, repo_id: &str) -> Result<PathBuf> {
        let safe = Self::validate_repo_id(repo_id)?;
        Ok(self.base_path.join("repos").join(format!("{safe}.db")))
    }

    /// Opens an existing repository database by `repo_id`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NotIndexed`] if no database exists for `repo_id`.
    pub fn open(&self, repo_id: &str) -> Result<RepoDb> {
        let path = self.db_path(repo_id)?;
        if !path.exists() {
            return Err(Error::NotIndexed(repo_id.to_string()));
        }
        RepoDb::open_existing(&path)
    }

    /// Opens or creates a repository database for `repo_id`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Storage`] or [`Error::Io`] on failure.
    pub fn open_or_create(&self, repo_id: &str) -> Result<RepoDb> {
        let path = self.db_path(repo_id)?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        RepoDb::open_or_create(&path)
    }

    /// Lists metadata for all indexed repositories in the store.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Io`] if the repos directory cannot be read.
    pub fn list_repos(&self) -> Result<Vec<RepoMeta>> {
        let repos_dir = self.base_path.join("repos");
        if !repos_dir.exists() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for entry in fs::read_dir(&repos_dir)?.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("db") {
                continue;
            }
            if let Ok(db) = RepoDb::open_existing(&path)
                && let Ok(meta) = db.load_meta()
            {
                out.push(meta);
            }
        }
        out.sort_by(|a, b| a.repo_id.cmp(&b.repo_id));
        Ok(out)
    }

    /// Deletes the SQLite database (and WAL/SHM sidecars) for `repo_id`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidInput`] if `repo_id` is invalid.
    pub fn delete_repo(&self, repo_id: &str) -> Result<bool> {
        let path = self.db_path(repo_id)?;
        if !path.exists() {
            return Ok(false);
        }
        fs::remove_file(&path)?;
        for suffix in ["-wal", "-shm"] {
            let sidecar = PathBuf::from(format!("{}{suffix}", path.display()));
            if sidecar.exists() {
                let _ = fs::remove_file(sidecar);
            }
        }
        Ok(true)
    }

    /// Checks whether any legacy JSON indexes exist under `<base_path>/local/`.
    pub fn has_legacy_json_indexes(&self) -> bool {
        let legacy = self.base_path.join("local");
        if !legacy.is_dir() {
            return false;
        }
        fs::read_dir(legacy)
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .any(|e| e.path().join("index.json").exists())
    }
}

impl RepoDb {
    fn open_existing(path: &Path) -> Result<Self> {
        let conn = Connection::open(path)?;
        configure_pragmas(&conn)?;
        let version = read_schema_version(&conn)?;
        if version != Some(SCHEMA_VERSION) {
            return Err(Error::Storage(format!(
                "incompatible schema version in {}, re-run `munchrs index --full`",
                path.display()
            )));
        }
        Ok(Self { conn })
    }

    fn open_or_create(path: &Path) -> Result<Self> {
        let conn = Connection::open(path)?;
        configure_pragmas(&conn)?;
        init_schema(&conn)?;
        Ok(Self { conn })
    }

    /// Replaces the entire repository index in a single atomic transaction.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Storage`] on SQLite failures.
    pub fn replace_all(
        &mut self,
        repo_id: &str,
        name: &str,
        folder_path: &str,
        git_head: &str,
        files: &[FilePayload],
    ) -> Result<RepoMeta> {
        let now_rfc = Utc::now().to_rfc3339();
        let now_epoch = Utc::now().timestamp();

        let tx = self.conn.transaction()?;
        tx.execute_batch(
            "DELETE FROM symbol_refs;
             DELETE FROM imports;
             DELETE FROM symbols_fts;
             DELETE FROM symbols;
             DELETE FROM files;",
        )?;

        for file in files {
            insert_file_payload(&tx, file)?;
        }

        write_meta(&tx, "schema_version", &SCHEMA_VERSION.to_string())?;
        write_meta(&tx, "repo_id", repo_id)?;
        write_meta(&tx, "name", name)?;
        write_meta(&tx, "folder_path", folder_path)?;
        write_meta(&tx, "indexed_at", &now_rfc)?;
        write_meta(&tx, "git_head", git_head)?;
        write_meta(&tx, "last_sync_epoch", &now_epoch.to_string())?;

        tx.commit()?;
        self.load_meta()
    }

    /// Applies incremental upserts and deletions in a single SQLite transaction.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Storage`] on SQLite failures.
    pub fn apply_incremental(
        &mut self,
        upserts: &[FilePayload],
        deleted_paths: &[String],
        git_head: &str,
    ) -> Result<RepoMeta> {
        let now_rfc = Utc::now().to_rfc3339();
        let now_epoch = Utc::now().timestamp();

        let tx = self.conn.transaction()?;
        for path in deleted_paths {
            delete_file_rows(&tx, path)?;
        }
        for file in upserts {
            delete_file_rows(&tx, &file.path)?;
            insert_file_payload(&tx, file)?;
        }

        write_meta(&tx, "indexed_at", &now_rfc)?;
        write_meta(&tx, "git_head", git_head)?;
        write_meta(&tx, "last_sync_epoch", &now_epoch.to_string())?;

        tx.commit()?;
        self.load_meta()
    }

    /// Records the current timestamp as the latest git staleness check.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Storage`] on SQLite failures.
    pub fn touch_sync_epoch(&self, epoch: i64, git_head: &str) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES (?1, ?2)",
            params!["last_sync_epoch", epoch.to_string()],
        )?;
        if !git_head.is_empty() {
            self.conn.execute(
                "INSERT OR REPLACE INTO meta(key, value) VALUES (?1, ?2)",
                params!["git_head", git_head],
            )?;
        }
        Ok(())
    }

    /// Loads repository metadata and summary counts.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Storage`] on SQLite failures.
    pub fn load_meta(&self) -> Result<RepoMeta> {
        let mut kv = HashMap::new();
        let mut stmt = self.conn.prepare("SELECT key, value FROM meta")?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (k, v) = row?;
            kv.insert(k, v);
        }

        let file_count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM files", [], |r| r.get(0))?;
        let symbol_count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM symbols", [], |r| r.get(0))?;

        let mut languages = BTreeMap::new();
        let mut lang_stmt = self
            .conn
            .prepare("SELECT language, COUNT(*) FROM files GROUP BY language")?;
        let lang_rows = lang_stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?;
        for row in lang_rows {
            let (lang, count) = row?;
            if !lang.is_empty() {
                languages.insert(lang, count.max(0) as usize);
            }
        }

        Ok(RepoMeta {
            repo_id: kv.remove("repo_id").unwrap_or_default(),
            name: kv.remove("name").unwrap_or_default(),
            folder_path: kv.remove("folder_path").unwrap_or_default(),
            indexed_at: kv.remove("indexed_at").unwrap_or_default(),
            git_head: kv.remove("git_head").unwrap_or_default(),
            last_sync_epoch: kv
                .remove("last_sync_epoch")
                .and_then(|v| v.parse::<i64>().ok())
                .unwrap_or(0),
            file_count: file_count.max(0) as usize,
            symbol_count: symbol_count.max(0) as usize,
            languages,
        })
    }

    /// Returns a map of relative path -> SHA-256 content hash for all indexed
    /// files.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Storage`] on SQLite failures.
    pub fn file_hashes(&self) -> Result<HashMap<String, String>> {
        let mut map = HashMap::new();
        let mut stmt = self.conn.prepare("SELECT path, content_hash FROM files")?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (path, hash) = row?;
            map.insert(path, hash);
        }
        Ok(map)
    }

    /// Lists indexed files optionally filtered by a path prefix.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Storage`] on SQLite failures.
    pub fn list_files(&self, prefix: &str) -> Result<Vec<IndexedFile>> {
        let mut stmt = self.conn.prepare(
            "SELECT path, language, content_hash, symbol_count
             FROM files
             ORDER BY path ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(IndexedFile {
                path: row.get(0)?,
                language: row.get(1)?,
                content_hash: row.get(2)?,
                symbol_count: row.get::<_, i64>(3)?.max(0) as usize,
            })
        })?;

        let mut files = Vec::new();
        for row in rows {
            let file = row?;
            if prefix.is_empty() || file.path.starts_with(prefix) {
                files.push(file);
            }
        }
        Ok(files)
    }

    /// Returns the combined raw import block for `file`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Storage`] on SQLite failures.
    pub fn file_imports_text(&self, file: &str) -> Result<String> {
        let text: Option<String> = self
            .conn
            .query_row(
                "SELECT imports_text FROM files WHERE path = ?1",
                params![file],
                |row| row.get(0),
            )
            .optional()?;
        Ok(text.unwrap_or_default())
    }

    /// Returns symbol kind counts across the repository.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Storage`] on SQLite failures.
    pub fn symbol_kind_counts(&self) -> Result<BTreeMap<String, usize>> {
        let mut counts = BTreeMap::new();
        let mut stmt = self
            .conn
            .prepare("SELECT kind, COUNT(*) FROM symbols GROUP BY kind")?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?;
        for row in rows {
            let (kind, count) = row?;
            counts.insert(kind, count.max(0) as usize);
        }
        Ok(counts)
    }

    /// Lists all symbols defined in `file`, ordered by start line.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Storage`] on SQLite failures.
    pub fn symbols_in_file(&self, file: &str) -> Result<Vec<Symbol>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, file, name, qualified_name, kind, language, signature,
                    docstring, summary, decorators_json, keywords_json, parent,
                    line, end_line, byte_offset, byte_length, content_hash
             FROM symbols
             WHERE file = ?1
             ORDER BY line ASC, byte_offset ASC",
        )?;
        let rows = stmt.query_map(params![file], row_to_symbol)?;
        let mut symbols = Vec::new();
        for row in rows {
            symbols.push(row?);
        }
        Ok(symbols)
    }

    /// Looks up a single symbol by its primary key ID in `O(1)`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Storage`] on SQLite failures.
    pub fn get_symbol(&self, symbol_id: &str) -> Result<Option<Symbol>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, file, name, qualified_name, kind, language, signature,
                    docstring, summary, decorators_json, keywords_json, parent,
                    line, end_line, byte_offset, byte_length, content_hash
             FROM symbols
             WHERE id = ?1",
        )?;
        Ok(stmt
            .query_row(params![symbol_id], row_to_symbol)
            .optional()?)
    }

    /// Searches symbols using SQLite FTS5 BM25 ranking with exact-name boost
    /// and substring fallback.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Storage`] on SQLite failures.
    pub fn search_symbols(
        &self,
        query: &str,
        kind: Option<&str>,
        language: Option<&str>,
        file_pattern: Option<&str>,
        max_results: usize,
    ) -> Result<(Vec<ScoredSymbol>, usize)> {
        let query_trimmed = query.trim();
        if query_trimmed.is_empty() {
            return Ok((Vec::new(), 0));
        }

        let query_lower = query_trimmed.to_lowercase();
        let mut candidates: Vec<ScoredSymbol> = Vec::new();
        let mut seen_ids = std::collections::HashSet::new();

        // Phase 1: FTS5 BM25 search with prefix tokens.
        if let Some(fts_query) = build_fts_query(query_trimmed) {
            let mut stmt = self.conn.prepare(
                "SELECT s.id, s.kind, s.name, s.file, s.line, s.signature,
                        bm25(symbols_fts, 10.0, 8.0, 4.0, 2.0, 1.0) AS rank
                 FROM symbols_fts
                 JOIN symbols s ON s.id = symbols_fts.id
                 WHERE symbols_fts MATCH ?1
                   AND (?2 IS NULL OR s.kind = ?2)
                   AND (?3 IS NULL OR s.language = ?3)
                 ORDER BY rank ASC
                 LIMIT 500",
            )?;
            if let Ok(rows) = stmt.query_map(params![fts_query, kind, language], |row| {
                let id: String = row.get(0)?;
                let k: String = row.get(1)?;
                let name: String = row.get(2)?;
                let file: String = row.get(3)?;
                let line = row.get::<_, i64>(4)?.max(0) as usize;
                let signature: String = row.get(5)?;
                let bm25_rank: f64 = row.get(6)?;
                Ok((id, k, name, file, line, signature, bm25_rank))
            }) {
                for row in rows.flatten() {
                    let (id, k, name, file, line, signature, bm25_rank) = row;
                    if let Some(fp) = file_pattern
                        && !match_glob_pattern(&file, fp)
                    {
                        continue;
                    }
                    let boost = exact_match_boost(&name, &signature, &query_lower);
                    // FTS5 bm25() returns negative scores where more negative is better.
                    let score = ((-bm25_rank * 10.0).round() as i64).max(1) + boost;
                    seen_ids.insert(id.clone());
                    candidates.push(ScoredSymbol {
                        id,
                        kind: k,
                        name,
                        file,
                        line,
                        signature,
                        score,
                    });
                }
            }
        }

        // Phase 2: Substring fallback for partial identifier queries (e.g. `toon` in `format_toon`).
        if candidates.len() < max_results {
            let like_pat = format!("%{query_lower}%");
            let mut stmt = self.conn.prepare(
                "SELECT id, kind, name, file, line, signature
                 FROM symbols
                 WHERE (LOWER(name) LIKE ?1
                        OR LOWER(qualified_name) LIKE ?1
                        OR LOWER(signature) LIKE ?1
                        OR LOWER(summary) LIKE ?1)
                   AND (?2 IS NULL OR kind = ?2)
                   AND (?3 IS NULL OR language = ?3)
                 LIMIT 500",
            )?;
            let rows = stmt.query_map(params![like_pat, kind, language], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, i64>(4)?.max(0) as usize,
                    row.get::<_, String>(5)?,
                ))
            })?;
            for row in rows.flatten() {
                let (id, k, name, file, line, signature) = row;
                if seen_ids.contains(&id) {
                    continue;
                }
                if let Some(fp) = file_pattern
                    && !match_glob_pattern(&file, fp)
                {
                    continue;
                }
                let score = exact_match_boost(&name, &signature, &query_lower).max(1);
                seen_ids.insert(id.clone());
                candidates.push(ScoredSymbol {
                    id,
                    kind: k,
                    name,
                    file,
                    line,
                    signature,
                    score,
                });
            }
        }

        candidates.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.file.cmp(&b.file)));
        let total = candidates.len();
        candidates.truncate(max_results);
        Ok((candidates, total))
    }

    /// Finds files whose imports reference `target_query` (file path, module
    /// stem, or import path).
    ///
    /// # Errors
    ///
    /// Returns [`Error::Storage`] on SQLite failures.
    pub fn find_importers(
        &self,
        target_query: &str,
        max_results: usize,
    ) -> Result<Vec<ImporterMatch>> {
        let normalized = target_query.trim().trim_start_matches("./");
        let stem = Path::new(normalized)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(normalized);
        let dotted = normalized
            .trim_start_matches("src/")
            .trim_end_matches(".rs")
            .trim_end_matches(".py")
            .trim_end_matches(".ts")
            .trim_end_matches(".tsx")
            .trim_end_matches(".js")
            .trim_end_matches("/mod")
            .trim_end_matches("/index")
            .replace('/', ".");
        let rust_path = dotted.replace('.', "::");

        let mut stmt = self.conn.prepare(
            "SELECT source_file, line, target, raw
             FROM imports
             ORDER BY source_file ASC, line ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(ImporterMatch {
                file: row.get(0)?,
                line: row.get::<_, i64>(1)?.max(0) as usize,
                target: row.get(2)?,
                raw: row.get(3)?,
            })
        })?;

        let mut matches = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for row in rows {
            let item = row?;
            if item.file == normalized {
                continue;
            }
            if import_matches(&item.target, normalized, stem, &dotted, &rust_path)
                && seen.insert((item.file.clone(), item.line))
            {
                matches.push(item);
                if matches.len() >= max_results {
                    break;
                }
            }
        }
        Ok(matches)
    }

    /// Finds symbol references or call sites matching `symbol_name`, returning
    /// the bounded matches alongside the total matching count.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Storage`] on SQLite failures.
    pub fn find_references(
        &self,
        symbol_name: &str,
        only_calls: bool,
        max_results: usize,
    ) -> Result<(Vec<ReferenceMatch>, usize)> {
        // Allow passing either a bare symbol name or a full symbol ID.
        let target_name = extract_name_from_query(symbol_name);
        let kind_filter: Option<&str> = if only_calls { Some("call") } else { None };

        let total: i64 = self.conn.query_row(
            "SELECT COUNT(*)
             FROM symbol_refs
             WHERE target_name = ?1
               AND (?2 IS NULL OR kind = ?2)",
            params![target_name, kind_filter],
            |row| row.get(0),
        )?;

        let mut stmt = self.conn.prepare(
            "SELECT source_file, line, COALESCE(caller_symbol_id, ''), target_name, kind
             FROM symbol_refs
             WHERE target_name = ?1
               AND (?2 IS NULL OR kind = ?2)
             ORDER BY source_file ASC, line ASC
             LIMIT ?3",
        )?;
        let rows = stmt.query_map(
            params![target_name, kind_filter, max_results as i64],
            |row| {
                Ok(ReferenceMatch {
                    file: row.get(0)?,
                    line: row.get::<_, i64>(1)?.max(0) as usize,
                    caller: row.get(2)?,
                    target: row.get(3)?,
                    kind: row.get(4)?,
                })
            },
        )?;

        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok((out, total.max(0) as usize))
    }

    /// Groups all references or call sites for `symbol_name` by file, returning
    /// per-file summaries alongside `(total_refs, total_files)`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Storage`] on SQLite failures.
    pub fn summarize_references(
        &self,
        symbol_name: &str,
        only_calls: bool,
        max_files: usize,
    ) -> Result<(Vec<ReferenceFileSummary>, usize, usize)> {
        let target_name = extract_name_from_query(symbol_name);
        let kind_filter: Option<&str> = if only_calls { Some("call") } else { None };

        let mut stmt = self.conn.prepare(
            "SELECT source_file, line, COALESCE(caller_symbol_id, '')
             FROM symbol_refs
             WHERE target_name = ?1
               AND (?2 IS NULL OR kind = ?2)
             ORDER BY source_file ASC, line ASC",
        )?;
        let rows = stmt.query_map(params![target_name, kind_filter], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?.max(0) as usize,
                row.get::<_, String>(2)?,
            ))
        })?;

        let mut grouped: BTreeMap<String, (Vec<usize>, Vec<String>)> = BTreeMap::new();
        let mut total_refs = 0usize;
        for row in rows {
            let (file, line, caller_id) = row?;
            total_refs += 1;
            let entry = grouped.entry(file).or_default();
            entry.0.push(line);
            let caller_label = short_caller_label(&caller_id);
            if !caller_label.is_empty() && !entry.1.contains(&caller_label) {
                entry.1.push(caller_label);
            }
        }

        let total_files = grouped.len();
        let mut summaries: Vec<ReferenceFileSummary> = grouped
            .into_iter()
            .map(|(file, (lines, callers))| ReferenceFileSummary {
                file,
                count: lines.len(),
                lines: lines
                    .iter()
                    .map(usize::to_string)
                    .collect::<Vec<_>>()
                    .join(","),
                callers: callers.join(","),
            })
            .collect();
        summaries.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.file.cmp(&b.file)));
        summaries.truncate(max_files);
        Ok((summaries, total_refs, total_files))
    }
}

/// Resolves a relative file path safely inside `folder_path`.
pub fn resolve_original_file(folder_path: &Path, relative: &str) -> Result<PathBuf> {
    if relative.contains("..") {
        return Err(Error::InvalidPath(relative.to_string()));
    }
    let root = folder_path
        .canonicalize()
        .map_err(|_| Error::InvalidPath(folder_path.display().to_string()))?;
    let candidate = root.join(relative);
    let resolved = candidate
        .canonicalize()
        .map_err(|_| Error::InvalidPath(relative.to_string()))?;
    if !resolved.starts_with(&root) {
        return Err(Error::InvalidPath(relative.to_string()));
    }
    Ok(resolved)
}

/// Reads a symbol's exact source bytes directly from the original file on disk.
///
/// # Errors
///
/// Returns [`Error::InvalidPath`] or [`Error::Io`] if the file cannot be read
/// or byte bounds are out of range.
pub fn read_symbol_source(folder_path: &Path, sym: &Symbol) -> Result<String> {
    let file_path = resolve_original_file(folder_path, &sym.file)?;
    let data = fs::read(&file_path)?;
    let end = sym.byte_offset.saturating_add(sym.byte_length);
    if end > data.len() {
        return Err(Error::Storage(format!(
            "symbol span out of bounds for {} (run `munchrs index`)",
            sym.id
        )));
    }
    Ok(String::from_utf8_lossy(&data[sym.byte_offset..end]).to_string())
}

/// Computes the lowercase SHA-256 hex digest of UTF-8 file contents.
pub fn file_hash(content: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(content.as_bytes());
    format!("{:x}", hasher.finalize())
}

/// Matches a relative path against a glob pattern (either anchored or suffix).
pub fn match_glob_pattern(file_path: &str, pattern: &str) -> bool {
    glob::Pattern::new(pattern)
        .map(|p| p.matches(file_path))
        .unwrap_or(false)
        || glob::Pattern::new(&format!("*/{pattern}"))
            .map(|p| p.matches(file_path))
            .unwrap_or(false)
}

fn configure_pragmas(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA foreign_keys = ON;
         PRAGMA busy_timeout = 5000;",
    )?;
    Ok(())
}

fn read_schema_version(conn: &Connection) -> Result<Option<u32>> {
    let exists: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='meta')",
        [],
        |r| r.get(0),
    )?;
    if !exists {
        return Ok(None);
    }
    let val: Option<String> = conn
        .query_row(
            "SELECT value FROM meta WHERE key = 'schema_version'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    Ok(val.and_then(|v| v.parse::<u32>().ok()))
}

fn init_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS meta (
             key   TEXT PRIMARY KEY,
             value TEXT NOT NULL
         );

         CREATE TABLE IF NOT EXISTS files (
             path         TEXT PRIMARY KEY,
             language     TEXT NOT NULL,
             content_hash TEXT NOT NULL,
             symbol_count INTEGER NOT NULL,
             imports_text TEXT NOT NULL
         );

         CREATE TABLE IF NOT EXISTS symbols (
             id              TEXT PRIMARY KEY,
             file            TEXT NOT NULL,
             name            TEXT NOT NULL,
             qualified_name  TEXT NOT NULL,
             kind            TEXT NOT NULL,
             language        TEXT NOT NULL,
             signature       TEXT NOT NULL,
             docstring       TEXT NOT NULL,
             summary         TEXT NOT NULL,
             decorators_json TEXT NOT NULL,
             keywords_json   TEXT NOT NULL,
             parent          TEXT,
             line            INTEGER NOT NULL,
             end_line        INTEGER NOT NULL,
             byte_offset     INTEGER NOT NULL,
             byte_length     INTEGER NOT NULL,
             content_hash    TEXT NOT NULL
         );

         CREATE INDEX IF NOT EXISTS idx_symbols_file ON symbols(file);
         CREATE INDEX IF NOT EXISTS idx_symbols_name ON symbols(name);

         CREATE VIRTUAL TABLE IF NOT EXISTS symbols_fts USING fts5(
             id UNINDEXED,
             name,
             qualified_name,
             signature,
             summary,
             docstring,
             tokenize = 'unicode61 tokenchars ''_'''
         );

         CREATE TABLE IF NOT EXISTS imports (
             source_file TEXT NOT NULL,
             target      TEXT NOT NULL,
             raw         TEXT NOT NULL,
             line        INTEGER NOT NULL
         );

         CREATE INDEX IF NOT EXISTS idx_imports_file ON imports(source_file);
         CREATE INDEX IF NOT EXISTS idx_imports_target ON imports(target);

         CREATE TABLE IF NOT EXISTS symbol_refs (
             source_file      TEXT NOT NULL,
             caller_symbol_id TEXT,
             target_name      TEXT NOT NULL,
             kind             TEXT NOT NULL,
             line             INTEGER NOT NULL
         );

         CREATE INDEX IF NOT EXISTS idx_refs_file ON symbol_refs(source_file);
         CREATE INDEX IF NOT EXISTS idx_refs_target ON symbol_refs(target_name);",
    )?;
    Ok(())
}

fn write_meta(tx: &rusqlite::Transaction<'_>, key: &str, value: &str) -> Result<()> {
    tx.execute(
        "INSERT OR REPLACE INTO meta(key, value) VALUES (?1, ?2)",
        params![key, value],
    )?;
    Ok(())
}

fn delete_file_rows(tx: &rusqlite::Transaction<'_>, path: &str) -> Result<()> {
    tx.execute(
        "DELETE FROM symbol_refs WHERE source_file = ?1",
        params![path],
    )?;
    tx.execute("DELETE FROM imports WHERE source_file = ?1", params![path])?;
    tx.execute(
        "DELETE FROM symbols_fts WHERE id IN (SELECT id FROM symbols WHERE file = ?1)",
        params![path],
    )?;
    tx.execute("DELETE FROM symbols WHERE file = ?1", params![path])?;
    tx.execute("DELETE FROM files WHERE path = ?1", params![path])?;
    Ok(())
}

fn insert_file_payload(tx: &rusqlite::Transaction<'_>, file: &FilePayload) -> Result<()> {
    tx.execute(
        "INSERT INTO files(path, language, content_hash, symbol_count, imports_text)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            file.path,
            file.language,
            file.content_hash,
            file.symbols.len() as i64,
            file.imports_text,
        ],
    )?;

    let mut sym_stmt = tx.prepare_cached(
        "INSERT INTO symbols(
             id, file, name, qualified_name, kind, language, signature,
             docstring, summary, decorators_json, keywords_json, parent,
             line, end_line, byte_offset, byte_length, content_hash
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
    )?;
    let mut fts_stmt = tx.prepare_cached(
        "INSERT INTO symbols_fts(id, name, qualified_name, signature, summary, docstring)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )?;

    for sym in &file.symbols {
        let decorators_json = serde_json::to_string(&sym.decorators)?;
        let keywords_json = serde_json::to_string(&sym.keywords)?;
        sym_stmt.execute(params![
            sym.id,
            sym.file,
            sym.name,
            sym.qualified_name,
            sym.kind,
            sym.language,
            sym.signature,
            sym.docstring,
            sym.summary,
            decorators_json,
            keywords_json,
            sym.parent,
            sym.line as i64,
            sym.end_line as i64,
            sym.byte_offset as i64,
            sym.byte_length as i64,
            sym.content_hash,
        ])?;
        fts_stmt.execute(params![
            sym.id,
            sym.name,
            sym.qualified_name,
            sym.signature,
            sym.summary,
            sym.docstring,
        ])?;
    }

    let mut imp_stmt = tx.prepare_cached(
        "INSERT INTO imports(source_file, target, raw, line) VALUES (?1, ?2, ?3, ?4)",
    )?;
    for imp in &file.imports {
        imp_stmt.execute(params![file.path, imp.target, imp.raw, imp.line as i64])?;
    }

    let mut ref_stmt = tx.prepare_cached(
        "INSERT INTO symbol_refs(source_file, caller_symbol_id, target_name, kind, line)
         VALUES (?1, ?2, ?3, ?4, ?5)",
    )?;
    for sym_ref in &file.references {
        ref_stmt.execute(params![
            file.path,
            sym_ref.caller_symbol_id,
            sym_ref.target_name,
            sym_ref.kind.as_str(),
            sym_ref.line as i64,
        ])?;
    }

    Ok(())
}

fn row_to_symbol(row: &rusqlite::Row<'_>) -> rusqlite::Result<Symbol> {
    let decorators_json: String = row.get(9)?;
    let keywords_json: String = row.get(10)?;
    Ok(Symbol {
        id: row.get(0)?,
        file: row.get(1)?,
        name: row.get(2)?,
        qualified_name: row.get(3)?,
        kind: row.get(4)?,
        language: row.get(5)?,
        signature: row.get(6)?,
        docstring: row.get(7)?,
        summary: row.get(8)?,
        decorators: serde_json::from_str(&decorators_json).unwrap_or_default(),
        keywords: serde_json::from_str(&keywords_json).unwrap_or_default(),
        parent: row.get(11)?,
        line: row.get::<_, i64>(12)?.max(0) as usize,
        end_line: row.get::<_, i64>(13)?.max(0) as usize,
        byte_offset: row.get::<_, i64>(14)?.max(0) as usize,
        byte_length: row.get::<_, i64>(15)?.max(0) as usize,
        content_hash: row.get(16)?,
    })
}

fn build_fts_query(query: &str) -> Option<String> {
    let tokens: Vec<String> = query
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|t| !t.is_empty())
        .map(|t| format!("\"{t}\"*"))
        .collect();
    if tokens.is_empty() {
        None
    } else {
        Some(tokens.join(" AND "))
    }
}

fn exact_match_boost(name: &str, signature: &str, query_lower: &str) -> i64 {
    let name_lower = name.to_lowercase();
    let mut boost = 0i64;
    if name_lower == query_lower {
        boost += 100;
    } else if name_lower.starts_with(query_lower) {
        boost += 50;
    } else if name_lower.contains(query_lower) {
        boost += 25;
    }
    if signature.to_lowercase().contains(query_lower) {
        boost += 10;
    }
    boost
}

fn import_matches(
    target: &str,
    normalized: &str,
    stem: &str,
    dotted: &str,
    rust_path: &str,
) -> bool {
    let t = target
        .trim()
        .trim_start_matches("./")
        .trim_start_matches("../");
    if t == normalized
        || (!dotted.is_empty() && t == dotted)
        || (!rust_path.is_empty() && t == rust_path)
    {
        return true;
    }
    if !dotted.is_empty()
        && (t.ends_with(&format!(".{dotted}")) || t.starts_with(&format!("{dotted}.")))
    {
        return true;
    }
    if !rust_path.is_empty()
        && (t.ends_with(&format!("::{rust_path}"))
            || t.starts_with(&format!("{rust_path}::"))
            || t.contains(&format!("::{rust_path}::")))
    {
        return true;
    }
    if stem.len() >= 2 && stem != "mod" && stem != "index" && stem != "__init__" {
        let segments: Vec<&str> = t.split(['/', '.', ':']).filter(|s| !s.is_empty()).collect();
        if segments.contains(&stem) {
            return true;
        }
    }
    false
}

fn extract_name_from_query(query: &str) -> &str {
    let trimmed = query.trim();
    if let Some((_, rest)) = trimmed.split_once("::") {
        let without_kind = rest.split('#').next().unwrap_or(rest);
        return without_kind.rsplit('.').next().unwrap_or(without_kind);
    }
    trimmed
}

fn short_caller_label(caller_id: &str) -> String {
    if caller_id.is_empty() {
        return String::new();
    }
    let after_file = caller_id.split_once("::").map_or(caller_id, |(_, r)| r);
    after_file
        .split('#')
        .next()
        .unwrap_or(after_file)
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse_file;
    use crate::summarizer::summarize_symbols;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(label: &str) -> Self {
            let id = COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "munchrs-db-test-{label}-{}-{id}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn test_repo_id_disambiguates_same_basename() {
        let a = Path::new("/work/app/backend");
        let b = Path::new("/personal/app/backend");
        let id_a = IndexStore::repo_id_for_path(a);
        let id_b = IndexStore::repo_id_for_path(b);
        assert!(id_a.starts_with("backend-"));
        assert!(id_b.starts_with("backend-"));
        assert_ne!(id_a, id_b);
    }

    #[test]
    fn test_sqlite_fts5_search_and_incremental_update() {
        let tmp = TestDir::new("fts5");
        let store = IndexStore::new(Some(&tmp.0));
        let mut db = store.open_or_create("demo-12345678").unwrap();

        let src = "use crate::auth::Token;\npub fn verify_token(t: Token) { check_sig(); }\nfn check_sig() {}\n";
        let mut parsed = parse_file(src, "src/auth.rs", "rust");
        summarize_symbols(&mut parsed.symbols);

        let payload = FilePayload {
            path: "src/auth.rs".into(),
            language: "rust".into(),
            content_hash: file_hash(src),
            symbols: parsed.symbols,
            imports: parsed.imports,
            imports_text: parsed.imports_text,
            references: parsed.references,
        };

        let meta = db
            .replace_all("demo-12345678", "demo", "/tmp/demo", "abc123", &[payload])
            .unwrap();
        assert_eq!(meta.file_count, 1);
        assert_eq!(meta.symbol_count, 2);

        let (hits, total) = db
            .search_symbols("verify_token", None, None, None, 10)
            .unwrap();
        assert_eq!(total, 1);
        assert_eq!(hits[0].name, "verify_token");

        let (callers, total_callers) = db.find_references("check_sig", true, 10).unwrap();
        assert_eq!(total_callers, 1);
        assert_eq!(callers.len(), 1);
        assert_eq!(callers[0].caller, "src/auth.rs::verify_token#function");

        // Delete the file incrementally and confirm symbols and refs are purged.
        let updated = db
            .apply_incremental(&[], &["src/auth.rs".to_string()], "def456")
            .unwrap();
        assert_eq!(updated.file_count, 0);
        assert_eq!(updated.symbol_count, 0);
        assert!(
            db.find_references("check_sig", true, 10)
                .unwrap()
                .0
                .is_empty()
        );
    }
}
