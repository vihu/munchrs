//! Index persistence and git-aware incremental synchronization.

pub mod db;
pub mod sync;

pub use db::{
    FilePayload, ImporterMatch, IndexStore, IndexedFile, ReferenceFileSummary, ReferenceMatch,
    RepoDb, RepoMeta, ScoredSymbol, file_hash, match_glob_pattern, read_symbol_source,
    resolve_original_file,
};
pub use sync::{MAX_AUTO_SYNC_FILES, SyncOutcome, find_git_root, get_git_head, sync_if_stale};
