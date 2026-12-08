//! Synchronous `clap` command-line interface and embedded `SKILL.md` installer.

use crate::error::{Error, Result};
use crate::format::OutputFormat;
use crate::storage::IndexStore;
use crate::tools::graph::{
    ReferenceOptions, ReferenceScope, ReferenceView, find_importers, find_references,
};
use crate::tools::index_folder::{IndexOptions, index_folder};
use crate::tools::outline::{get_files_outline, get_repo_outline};
use crate::tools::repos::{drop_repo, list_repos};
use crate::tools::search::{FindOptions, find_symbols, grep_text};
use crate::tools::show::{ShowOptions, show_symbols, slice_file};
use crate::tools::tree::get_file_tree;
use clap::{Parser, Subcommand, ValueEnum};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

/// Embedded `agentskills.io` skill file shipped inside the single binary.
pub const EMBEDDED_SKILL: &str = include_str!("../skills/munchrs/SKILL.md");

/// Token-efficient codebase indexing and symbol retrieval CLI for AI agents.
#[derive(Parser, Debug)]
#[command(
    name = "munchrs",
    version,
    about = "Token-efficient codebase indexing and symbol retrieval CLI for AI agents"
)]
pub struct Cli {
    /// Repository ID, name, or path (defaults to current working directory).
    #[arg(short = 'r', long = "repo", global = true)]
    pub repo: Option<String>,

    /// Output format (`toon`, `json`, or `plain`).
    #[arg(short = 'f', long = "format", global = true, value_enum)]
    pub format: Option<OutputFormat>,

    /// Custom index storage directory (defaults to `~/.munchrs`).
    #[arg(long = "store", global = true, env = "CODE_INDEX_PATH")]
    pub store: Option<PathBuf>,

    /// Log level filter (`error`, `warn`, `info`, `debug`, `trace`).
    #[arg(
        long = "log-level",
        global = true,
        default_value = "warn",
        env = "MUNCHRS_LOG_LEVEL"
    )]
    pub log_level: String,

    /// Optional log file path (logs to stderr when omitted).
    #[arg(long = "log-file", global = true, env = "MUNCHRS_LOG_FILE")]
    pub log_file: Option<PathBuf>,

    /// Subcommand to execute.
    #[command(subcommand)]
    pub command: Command,
}

/// Top-level `munchrs` subcommands.
#[derive(Subcommand, Debug)]
pub enum Command {
    /// Index a local repository folder (incremental by default).
    Index {
        /// Folder path to index (defaults to `.`).
        #[arg(default_value = ".")]
        path: String,
        /// Rebuild the entire index from scratch instead of incrementally.
        #[arg(long)]
        full: bool,
        /// Additional gitignore-style patterns to exclude.
        #[arg(long = "ignore")]
        ignore: Vec<String>,
        /// Follow symbolic links inside the repository root.
        #[arg(long)]
        follow_symlinks: bool,
    },

    /// List all indexed repositories.
    Repos,

    /// Remove an indexed repository from the store.
    Drop {
        /// Optional repository ID or name (defaults to `-r` or CWD).
        target: Option<String>,
    },

    /// Show repository overview (no files) or symbol outline for one or more files.
    Outline {
        /// Optional relative file paths within the repository.
        files: Vec<String>,
    },

    /// Show the indexed file tree, optionally filtered by a path prefix.
    Tree {
        /// Optional path prefix filter (for example `src/`).
        #[arg(default_value = "")]
        prefix: String,
    },

    /// Search symbols using SQLite FTS5 BM25 ranking.
    Find {
        /// Search query matching names, signatures, summaries, or docstrings.
        query: String,
        /// Filter by symbol kind (`function`, `method`, `class`, `type`, `constant`).
        #[arg(long)]
        kind: Option<String>,
        /// Filter by language (for example `rust`, `typescript`, `python`).
        #[arg(long)]
        lang: Option<String>,
        /// Filter by relative file glob (for example `src/**/*.rs`).
        #[arg(long)]
        glob: Option<String>,
        /// Maximum number of results to return.
        #[arg(short = 'n', long = "limit", default_value_t = 10)]
        limit: usize,
    },

    /// Full-text case-insensitive search across indexed files.
    Grep {
        /// Substring to search for.
        query: String,
        /// Filter by relative file glob (for example `*.rs`).
        #[arg(long)]
        glob: Option<String>,
        /// Maximum number of matching lines to return.
        #[arg(short = 'n', long = "limit", default_value_t = 20)]
        limit: usize,
    },

    /// Show full source code of one or more symbols by ID.
    Show {
        /// Symbol IDs from `outline` or `find`.
        #[arg(required = true)]
        symbol_ids: Vec<String>,
        /// Include `N` surrounding context lines before and after each symbol.
        #[arg(short = 'C', long = "context", default_value_t = 0)]
        context: usize,
        /// Include the file's import/use block alongside each symbol.
        #[arg(long)]
        bundle: bool,
        /// Verify current source hash matches the indexed content hash.
        #[arg(long)]
        verify: bool,
    },

    /// Read an inclusive 1-indexed line range (`START:END`) from a file.
    Slice {
        /// Relative file path inside the repository.
        file: String,
        /// Line range in `START:END` format (for example `1:40`).
        range: String,
    },

    /// Find files that import a target file or module path.
    Importers {
        /// Target relative file path or module name.
        target: String,
        /// Maximum number of importer matches to return.
        #[arg(short = 'n', long = "limit", default_value_t = 50)]
        limit: usize,
    },

    /// Find all references and call sites for a symbol name or symbol ID.
    Refs {
        /// Symbol name or full symbol ID.
        symbol: String,
        /// Group matches by file with counts, line numbers, and caller names.
        #[arg(long)]
        summary: bool,
        /// Maximum number of matches (or files with `--summary`) to return.
        #[arg(short = 'n', long = "limit", default_value_t = 100)]
        limit: usize,
    },

    /// Find call sites invoking a symbol name or symbol ID.
    Callers {
        /// Symbol name or full symbol ID.
        symbol: String,
        /// Group call sites by file with counts, line numbers, and caller names.
        #[arg(long)]
        summary: bool,
        /// Maximum number of call sites (or files with `--summary`) to return.
        #[arg(short = 'n', long = "limit", default_value_t = 100)]
        limit: usize,
    },

    /// Print or install the embedded `agentskills.io` `SKILL.md` file.
    Skill {
        /// Skill subcommand.
        #[command(subcommand)]
        action: SkillAction,
    },
}

/// Actions under `munchrs skill`.
#[derive(Subcommand, Debug)]
pub enum SkillAction {
    /// Print the embedded `SKILL.md` to stdout.
    Print,
    /// Install `SKILL.md` into an agent skill directory.
    Install {
        /// Target agent layout.
        #[arg(long, value_enum, default_value_t = SkillAgent::Universal)]
        agent: SkillAgent,
        /// Install into the current project instead of the user home directory.
        #[arg(long)]
        project: bool,
        /// Explicit destination directory override.
        #[arg(long)]
        dir: Option<PathBuf>,
    },
}

/// Supported agent skill installation targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum SkillAgent {
    /// Portable `.agents/skills/munchrs/SKILL.md` (`~/.agents/skills/` or `./.agents/skills/`).
    Universal,
    /// Claude Code (`~/.claude/skills/munchrs/SKILL.md` or `./.claude/skills/`).
    Claude,
    /// Codex (`~/.codex/skills/munchrs/SKILL.md` or `./.codex/skills/`).
    Codex,
    /// Cursor (`~/.cursor/skills/munchrs/SKILL.md` or `./.cursor/skills/`).
    Cursor,
    /// Antigravity (`~/.gemini/config/skills/munchrs/SKILL.md` or `./.agents/skills/`).
    Antigravity,
}

/// Executes a parsed CLI command using the current working directory.
///
/// # Errors
///
/// Returns a typed [`Error`] describing any repository, storage, or I/O
/// failure.
pub fn run(cli: Cli) -> Result<String> {
    let cwd = env::current_dir()?;
    run_in_dir(cli, &cwd)
}

/// Executes a parsed CLI command with an explicit working directory (useful for
/// testing).
///
/// # Errors
///
/// Returns a typed [`Error`] describing any repository, storage, or I/O
/// failure.
pub fn run_in_dir(cli: Cli, cwd: &Path) -> Result<String> {
    let store = IndexStore::new(cli.store.as_deref());
    let repo_arg = cli.repo.as_deref();

    match cli.command {
        Command::Index {
            path,
            full,
            ignore,
            follow_symlinks,
        } => {
            let resolved_path = if path == "." {
                cwd.to_string_lossy().to_string()
            } else {
                path
            };
            let opts = IndexOptions {
                extra_ignore_patterns: ignore,
                follow_symlinks,
                full_rebuild: full,
            };
            index_folder(
                &resolved_path,
                &opts,
                &store,
                cli.format.unwrap_or(OutputFormat::Toon),
            )
        }
        Command::Repos => list_repos(&store, cli.format.unwrap_or(OutputFormat::Toon)),
        Command::Drop { target } => drop_repo(
            target.as_deref().or(repo_arg),
            cwd,
            &store,
            cli.format.unwrap_or(OutputFormat::Toon),
        ),
        Command::Outline { files } => {
            if files.is_empty() {
                get_repo_outline(
                    repo_arg,
                    cwd,
                    &store,
                    cli.format.unwrap_or(OutputFormat::Toon),
                )
            } else {
                get_files_outline(
                    repo_arg,
                    &files,
                    cwd,
                    &store,
                    cli.format.unwrap_or(OutputFormat::Toon),
                )
            }
        }
        Command::Tree { prefix } => get_file_tree(
            repo_arg,
            &prefix,
            cwd,
            &store,
            cli.format.unwrap_or(OutputFormat::Toon),
        ),
        Command::Find {
            query,
            kind,
            lang,
            glob,
            limit,
        } => {
            let opts = FindOptions {
                kind: kind.as_deref(),
                language: lang.as_deref(),
                file_pattern: glob.as_deref(),
                max_results: limit,
            };
            find_symbols(
                repo_arg,
                &query,
                &opts,
                cwd,
                &store,
                cli.format.unwrap_or(OutputFormat::Toon),
            )
        }
        Command::Grep { query, glob, limit } => grep_text(
            repo_arg,
            &query,
            glob.as_deref(),
            limit,
            cwd,
            &store,
            cli.format.unwrap_or(OutputFormat::Toon),
        ),
        Command::Show {
            symbol_ids,
            context,
            bundle,
            verify,
        } => {
            let opts = ShowOptions {
                context_lines: context,
                bundle,
                verify,
            };
            show_symbols(
                repo_arg,
                &symbol_ids,
                opts,
                cwd,
                &store,
                cli.format.unwrap_or(OutputFormat::Plain),
            )
        }
        Command::Slice { file, range } => slice_file(
            repo_arg,
            &file,
            &range,
            cwd,
            &store,
            cli.format.unwrap_or(OutputFormat::Plain),
        ),
        Command::Importers { target, limit } => find_importers(
            repo_arg,
            &target,
            limit,
            cwd,
            &store,
            cli.format.unwrap_or(OutputFormat::Toon),
        ),
        Command::Refs {
            symbol,
            summary,
            limit,
        } => find_references(
            repo_arg,
            &symbol,
            ReferenceOptions {
                scope: ReferenceScope::All,
                view: if summary {
                    ReferenceView::Summary
                } else {
                    ReferenceView::Detailed
                },
                max_results: limit,
            },
            cwd,
            &store,
            cli.format.unwrap_or(OutputFormat::Toon),
        ),
        Command::Callers {
            symbol,
            summary,
            limit,
        } => find_references(
            repo_arg,
            &symbol,
            ReferenceOptions {
                scope: ReferenceScope::Calls,
                view: if summary {
                    ReferenceView::Summary
                } else {
                    ReferenceView::Detailed
                },
                max_results: limit,
            },
            cwd,
            &store,
            cli.format.unwrap_or(OutputFormat::Toon),
        ),
        Command::Skill { action } => handle_skill(action, cwd),
    }
}

fn handle_skill(action: SkillAction, cwd: &Path) -> Result<String> {
    match action {
        SkillAction::Print => Ok(EMBEDDED_SKILL.to_string()),
        SkillAction::Install {
            agent,
            project,
            dir,
        } => {
            let target_dir = match dir {
                Some(custom) => custom,
                None => default_skill_dir(agent, project, cwd)?,
            };
            fs::create_dir_all(&target_dir)?;
            let dest = target_dir.join("SKILL.md");
            fs::write(&dest, EMBEDDED_SKILL)?;
            Ok(format!("Installed munchrs skill to {}", dest.display()))
        }
    }
}

fn default_skill_dir(agent: SkillAgent, project: bool, cwd: &Path) -> Result<PathBuf> {
    if project {
        let rel = match agent {
            SkillAgent::Universal | SkillAgent::Antigravity => ".agents/skills/munchrs",
            SkillAgent::Claude => ".claude/skills/munchrs",
            SkillAgent::Codex => ".codex/skills/munchrs",
            SkillAgent::Cursor => ".cursor/skills/munchrs",
        };
        return Ok(cwd.join(rel));
    }

    let home = dirs::home_dir()
        .ok_or_else(|| Error::InvalidPath("unable to determine home directory".to_string()))?;
    let rel = match agent {
        SkillAgent::Universal => ".agents/skills/munchrs",
        SkillAgent::Claude => ".claude/skills/munchrs",
        SkillAgent::Codex => ".codex/skills/munchrs",
        SkillAgent::Cursor => ".cursor/skills/munchrs",
        SkillAgent::Antigravity => ".gemini/config/skills/munchrs",
    };
    Ok(home.join(rel))
}
