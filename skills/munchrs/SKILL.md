---
name: munchrs
description: Token-efficient codebase exploration CLI using tree-sitter AST indexes, FTS5 symbol search, context bundles, and call/import graphs. Use when exploring repositories, locating symbols, checking callers or importers before refactoring, or reading targeted symbols instead of whole files.
license: MIT
allowed-tools: "Bash(munchrs *)"
---

# Exploring codebases with `munchrs`

Prefer `munchrs` over reading whole source files. It keeps a per-repo SQLite WAL index under `~/.munchrs/repos/`, auto-resolves the current working directory, and syncs git changes on read. Batch multi-file outlines and multi-symbol reads to minimize shell turns.

## Workflow

1. **Index once (incremental by default; `--full` rebuilds):**
   ```sh
   munchrs index
   ```

2. **Orient (repo overview, directory tree, and batched file outlines):**
   ```sh
   munchrs outline
   munchrs tree src/
   munchrs outline src/main.rs src/lib.rs src/db.rs
   ```

3. **Locate symbols (FTS5/BM25):**
   ```sh
   munchrs find "parse_file" --kind function
   munchrs find "Store" --lang rust --glob "src/storage/**"
   ```

4. **Fetch exact symbol source (batch IDs; add `--bundle` for top-level imports):**
   ```sh
   munchrs show "<id1>" "<id2>" --bundle --context 3
   ```

5. **Trace blast radius before refactoring (`--summary` groups counts and lines per file):**
   ```sh
   munchrs importers src/storage/db.rs
   munchrs callers parse_file --summary
   munchrs refs Slug --summary
   ```

6. **Fallbacks for literals, comments, or non-symbol files:**
   ```sh
   munchrs grep "SCHEMA_VERSION" --glob "*.rs"
   munchrs slice Cargo.toml 1:40
   ```

## Formats and limits

- Structured commands output TOON v4.4 (`--format toon|json|plain`); `show` and `slice` default to plain text.
- Omit `-r/--repo` inside an indexed repo; pass `-r <name-or-id>` for another repo. Use `munchrs repos` and `munchrs drop`.
- `importers`, `refs`, and `callers` use static AST matching (imports, calls, type annotations, and `Type::method` qualifiers), not full type-checking. Verify dynamic dispatch or overloaded names with `munchrs grep`.
- Auto git sync refreshes up to 50 dirty files on read; above 50, `munchrs` writes a refresh notice to `stderr`.
