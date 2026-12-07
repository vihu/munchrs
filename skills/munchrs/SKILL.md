---
name: munchrs
description: Token-efficient codebase exploration CLI using tree-sitter AST indexes, FTS5 symbol search, context bundles, and call/import graphs. Use when exploring unfamiliar repositories, locating functions or types, checking callers/importers before refactoring, or reading targeted symbols instead of whole files.
license: MIT
allowed-tools: "Bash(munchrs *)"
---

# Exploring codebases with `munchrs`

Prefer `munchrs` over reading entire source files when exploring or navigating a codebase. `munchrs` keeps a local SQLite WAL index per repository under `~/.munchrs/repos/`, auto-resolves the current working directory, and syncs git changes automatically on read.

## Core workflow

1. **Ensure the repo is indexed (first run only):**
   ```sh
   munchrs index
   ```
   Incremental by default. Use `munchrs index --full` to rebuild from scratch.

2. **Orient in one call:**
   ```sh
   munchrs outline
   munchrs tree src/
   ```

3. **Find symbols by name, kind, language, or file glob:**
   ```sh
   munchrs find "parse_file" --kind function
   munchrs find "Store" --lang rust --glob "src/storage/**"
   ```

4. **Inspect a file's structure without reading its body:**
   ```sh
   munchrs outline src/storage/db.rs
   ```

5. **Fetch exact symbol source (and imports for safe editing):**
   ```sh
   munchrs show "src/storage/db.rs::IndexStore.open#method" --bundle
   munchrs show "<id1>" "<id2>" --context 5
   ```
   Pass `--verify` to confirm the file on disk matches the indexed symbol hash.

6. **Check refactor impact before editing:**
   ```sh
   munchrs importers src/storage/db.rs
   munchrs callers parse_file
   munchrs refs RepoMeta
   ```

7. **Fallbacks for non-symbol files, comments, or string literals:**
   ```sh
   munchrs grep "SCHEMA_VERSION" --glob "*.rs"
   munchrs slice Cargo.toml 1:40
   ```

## Output formats and flags

- Structured commands (`index`, `repos`, `outline`, `tree`, `find`, `grep`, `importers`, `refs`, `callers`) output compact TOON v4.4 by default (`--format toon|json|plain`).
- Code commands (`show`, `slice`) output plain readable blocks by default; pass `--format json` or `--format toon` for machine parsing.
- Omit `-r/--repo` when running inside an indexed repository. Pass `-r <name-or-id>` to query another indexed repo.
- Run `munchrs repos` to list indexed repos and `munchrs drop` to remove an index.

## Limits to keep in mind

- `importers`, `refs`, and `callers` use static tree-sitter AST matching (import statements, call nodes, and type identifiers), not full type-checker resolution. Verify dynamic dispatch or overloaded names with `munchrs grep`.
- Automatic git sync refreshes up to 50 changed files on read. If more than 50 files changed, `munchrs` prints a notice to `stderr` advising `munchrs index`.
