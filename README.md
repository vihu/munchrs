# munchrs

![GitHub Actions Workflow Status](https://img.shields.io/github/actions/workflow/status/vihu/munchrs/ci.yml)
![GitHub Release](https://img.shields.io/github/v/release/vihu/munchrs)

A fast, token-efficient codebase indexing and symbol retrieval CLI for AI coding agents.

**munchrs** is a single static Rust binary that indexes codebases using tree-sitter AST parsing into per-repository SQLite WAL databases with FTS5/BM25 search, git-aware auto-sync, spec-compliant [TOON v4.4](https://toonformat.dev) output, and an embedded `agentskills.io` `SKILL.md`.

## Install

Download a prebuilt binary from [Releases](https://github.com/vihu/munchrs/releases), or build from source:

```sh
git clone https://github.com/vihu/munchrs.git
cd munchrs
cargo build --release
# Binary at target/release/munchrs
```

Install the embedded agent skill:

```sh
munchrs skill install --agent claude       # ~/.claude/skills/munchrs/SKILL.md
munchrs skill install --agent antigravity  # ~/.gemini/config/skills/munchrs/SKILL.md
munchrs skill install --agent universal    # ~/.agents/skills/munchrs/SKILL.md
munchrs skill print                        # print SKILL.md to stdout
```

## Quick Start

All repo-scoped commands default to the current working directory and sync git changes automatically:

```sh
cd /path/to/repo
munchrs index                              # incremental by default (--full to rebuild)
munchrs outline                            # repo overview (languages, symbol kinds, dirs)
munchrs tree src/                          # indexed file tree
munchrs find "parse_file" --kind function  # FTS5/BM25 symbol search
munchrs outline src/storage/db.rs          # file symbol outline
munchrs show "src/storage/db.rs::IndexStore.open#method" --bundle
munchrs importers src/storage/db.rs        # files importing a target
munchrs callers parse_file                 # call sites invoking a symbol
munchrs refs RepoMeta                      # references and call sites
munchrs grep "SCHEMA_VERSION" --glob "*.rs"
munchrs slice Cargo.toml 1:40
```

## Commands

| Command | Description |
| --- | --- |
| `munchrs index [PATH]` | Index a local folder (incremental by default; `--full`, `--ignore`) |
| `munchrs repos` | List all indexed repositories |
| `munchrs drop [REPO]` | Remove an indexed repository from `~/.munchrs/repos/` |
| `munchrs outline [FILE]` | Repository overview (no file) or hierarchical file symbol outline |
| `munchrs tree [PREFIX]` | Indexed file tree with language and symbol counts |
| `munchrs find <QUERY>` | FTS5/BM25 ranked symbol search (`--kind`, `--lang`, `--glob`, `-n`) |
| `munchrs grep <QUERY>` | Case-insensitive full-text search across indexed files |
| `munchrs show <ID...>` | Fetch symbol source (`--bundle`, `--context N`, `--verify`) |
| `munchrs slice <FILE> <START:END>` | Read an inclusive 1-indexed line range from a file |
| `munchrs importers <TARGET>` | Find files importing a file or module |
| `munchrs refs <SYMBOL>` | Find references and call sites for a symbol |
| `munchrs callers <SYMBOL>` | Find call sites invoking a symbol |
| `munchrs skill print\|install` | Print or install the embedded `SKILL.md` |

## Output Formats

Pass `--format toon|json|plain` on any command:

- Structured commands default to spec-compliant TOON v4.4 with pipe delimiters (`|`).
- Source commands (`show`, `slice`) default to readable plain text blocks.
- Errors write to `stderr` with exit code `2` for not-found/invalid input and `1` for runtime failures.

## Supported Languages

Python, JavaScript (`.js`, `.jsx`, `.mjs`, `.cjs`), TypeScript (`.ts`, `.tsx`, `.mts`, `.cts`), Go, Rust, Java, PHP, Dart, C#, C, C++, Swift, Elixir, Erlang.

## Environment Variables

| Variable | Description |
| --- | --- |
| `CODE_INDEX_PATH` | Custom index storage directory (default: `~/.munchrs/`) |
| `MUNCHRS_LOG_LEVEL` | Log level filter (default: `warn`) |
| `MUNCHRS_LOG_FILE` | Path to log file (logs to `stderr` if unset) |
| `MUNCHRS_MAX_INDEX_FILES` | Maximum indexed files per repository (default: `10000`) |

## Credits

Originally inspired by [jcodemunch-mcp](https://github.com/jgravelle/jcodemunch-mcp).

## License

[MIT](LICENSE)
