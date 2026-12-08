//! End-to-end CLI integration tests for `munchrs`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("munchrs-int-{label}-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn munchrs_bin() -> &'static str {
    env!("CARGO_BIN_EXE_munchrs")
}

fn run_cli(cwd: &Path, store: &Path, args: &[&str]) -> Output {
    Command::new(munchrs_bin())
        .current_dir(cwd)
        .env("CODE_INDEX_PATH", store)
        .args(args)
        .output()
        .expect("failed to execute munchrs binary")
}

fn write_sample_repo(root: &Path) {
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("src/auth.rs"),
        r#"use std::collections::HashMap;

/// Verifies a bearer token.
pub fn verify_token(token: &str) -> bool {
    check_signature(token)
}

fn check_signature(raw: &str) -> bool {
    !raw.is_empty()
}
"#,
    )
    .unwrap();

    fs::write(
        root.join("src/main.rs"),
        r#"use crate::auth::verify_token;

fn main() {
    let ok = verify_token("abc");
    println!("{ok}");
}
"#,
    )
    .unwrap();

    fs::write(
        root.join("src/Button.tsx"),
        r#"import React from "react";

export function Button({ label }: { label: string }) {
    return <button>{label}</button>;
}
"#,
    )
    .unwrap();

    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
}

#[test]
fn test_full_cli_workflow_toon_json_bundle_slice_graph_and_skill() {
    let repo = TempDir::new("workflow-repo");
    let store = TempDir::new("workflow-store");
    write_sample_repo(repo.path());

    // 1. Index using CWD without `-r`.
    let idx = run_cli(repo.path(), store.path(), &["index"]);
    assert!(
        idx.status.success(),
        "index failed: {}",
        String::from_utf8_lossy(&idx.stderr)
    );
    let idx_out = String::from_utf8_lossy(&idx.stdout);
    let decoded_idx: serde_json::Value =
        toon_format::decode_default(&idx_out).expect("index TOON output should decode");
    assert_eq!(decoded_idx["files"], 3);

    // 2. List repos in JSON and verify count.
    let repos = run_cli(repo.path(), store.path(), &["repos", "--format", "json"]);
    assert!(repos.status.success());
    let repos_json: serde_json::Value = serde_json::from_slice(&repos.stdout).unwrap();
    assert_eq!(repos_json["count"], 1);

    // 3. Repo outline and file outline (TOON round-trips cleanly).
    let outline = run_cli(repo.path(), store.path(), &["outline"]);
    assert!(outline.status.success());
    let outline_val: serde_json::Value =
        toon_format::decode_default(&String::from_utf8_lossy(&outline.stdout)).unwrap();
    assert_eq!(outline_val["files"], 3);

    let file_outline = run_cli(repo.path(), store.path(), &["outline", "src/Button.tsx"]);
    assert!(file_outline.status.success());
    let fo_val: serde_json::Value =
        toon_format::decode_default(&String::from_utf8_lossy(&file_outline.stdout)).unwrap();
    assert_eq!(fo_val["symbols"][0]["name"], "Button");

    let multi_outline = run_cli(
        repo.path(),
        store.path(),
        &["outline", "src/auth.rs", "src/Button.tsx"],
    );
    assert!(multi_outline.status.success());
    let mo_val: serde_json::Value =
        toon_format::decode_default(&String::from_utf8_lossy(&multi_outline.stdout)).unwrap();
    assert_eq!(mo_val["count"], 2);
    assert_eq!(mo_val["files"][0]["file"], "src/auth.rs");
    assert_eq!(mo_val["files"][1]["file"], "src/Button.tsx");

    // 4. Tree command.
    let tree = run_cli(repo.path(), store.path(), &["tree", "src/"]);
    assert!(tree.status.success());
    let tree_val: serde_json::Value =
        toon_format::decode_default(&String::from_utf8_lossy(&tree.stdout)).unwrap();
    assert_eq!(tree_val["count"], 3);

    // 5. FTS5 find + show with `--bundle`, `--context`, and `--verify`.
    let find = run_cli(
        repo.path(),
        store.path(),
        &["find", "verify_token", "--kind", "function"],
    );
    assert!(find.status.success());
    let find_val: serde_json::Value =
        toon_format::decode_default(&String::from_utf8_lossy(&find.stdout)).unwrap();
    let sym_id = find_val["results"][0]["id"].as_str().unwrap().to_string();
    assert_eq!(sym_id, "src/auth.rs::verify_token#function");

    let show = run_cli(
        repo.path(),
        store.path(),
        &["show", &sym_id, "--bundle", "--context", "1", "--verify"],
    );
    assert!(show.status.success());
    let show_out = String::from_utf8_lossy(&show.stdout);
    assert!(show_out.contains("---imports---"));
    assert!(show_out.contains("use std::collections::HashMap;"));
    assert!(show_out.contains("pub fn verify_token"));
    assert!(!show_out.contains("warning:"));

    // 6. Grep and line-range slice fallback.
    let grep = run_cli(repo.path(), store.path(), &["grep", "verify_token"]);
    assert!(grep.status.success());
    let grep_val: serde_json::Value =
        toon_format::decode_default(&String::from_utf8_lossy(&grep.stdout)).unwrap();
    assert!(grep_val["returned"].as_u64().unwrap() >= 2);

    let slice = run_cli(repo.path(), store.path(), &["slice", "Cargo.toml", "1:2"]);
    assert!(slice.status.success());
    let slice_out = String::from_utf8_lossy(&slice.stdout);
    assert!(slice_out.contains("[package]"));
    assert!(slice_out.contains("name = \"demo\""));

    // 7. Graph queries: importers, callers, refs.
    let importers = run_cli(repo.path(), store.path(), &["importers", "src/auth.rs"]);
    assert!(importers.status.success());
    let imp_val: serde_json::Value =
        toon_format::decode_default(&String::from_utf8_lossy(&importers.stdout)).unwrap();
    assert_eq!(imp_val["importers"][0]["file"], "src/main.rs");

    let callers = run_cli(repo.path(), store.path(), &["callers", "verify_token"]);
    assert!(callers.status.success());
    let callers_val: serde_json::Value =
        toon_format::decode_default(&String::from_utf8_lossy(&callers.stdout)).unwrap();
    assert_eq!(callers_val["total"], 1);
    assert_eq!(callers_val["references"][0]["file"], "src/main.rs");
    assert_eq!(
        callers_val["references"][0]["caller"],
        "src/main.rs::main#function"
    );

    let callers_summary = run_cli(
        repo.path(),
        store.path(),
        &["callers", "verify_token", "--summary"],
    );
    assert!(callers_summary.status.success());
    let cs_val: serde_json::Value =
        toon_format::decode_default(&String::from_utf8_lossy(&callers_summary.stdout)).unwrap();
    assert_eq!(cs_val["total_refs"], 1);
    assert_eq!(cs_val["total_files"], 1);
    assert_eq!(cs_val["files"][0]["file"], "src/main.rs");
    assert_eq!(cs_val["files"][0]["callers"], "main");

    let refs = run_cli(repo.path(), store.path(), &["refs", "check_signature"]);
    assert!(refs.status.success());
    let refs_val: serde_json::Value =
        toon_format::decode_default(&String::from_utf8_lossy(&refs.stdout)).unwrap();
    assert_eq!(
        refs_val["references"][0]["caller"],
        "src/auth.rs::verify_token#function"
    );

    // 8. Skill print & install.
    let skill_print = run_cli(repo.path(), store.path(), &["skill", "print"]);
    assert!(skill_print.status.success());
    let skill_text = String::from_utf8_lossy(&skill_print.stdout);
    assert!(skill_text.starts_with("---\nname: munchrs\n"));

    let skill_dest = TempDir::new("skill-install");
    let skill_install = run_cli(
        repo.path(),
        store.path(),
        &[
            "skill",
            "install",
            "--dir",
            skill_dest.path().to_str().unwrap(),
        ],
    );
    assert!(skill_install.status.success());
    assert!(skill_dest.path().join("SKILL.md").exists());

    // 9. Error exit code (`2`) and stderr routing for missing symbol.
    let missing = run_cli(
        repo.path(),
        store.path(),
        &["show", "nope::missing#function"],
    );
    assert_eq!(missing.status.code(), Some(2));
    assert!(missing.stdout.is_empty());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("symbol not found"));

    // 10. Drop index cleanly.
    let drop = run_cli(repo.path(), store.path(), &["drop"]);
    assert!(drop.status.success());
    let repos_after = run_cli(repo.path(), store.path(), &["repos", "--format", "json"]);
    let repos_after_json: serde_json::Value = serde_json::from_slice(&repos_after.stdout).unwrap();
    assert_eq!(repos_after_json["count"], 0);
}

#[test]
fn test_git_auto_sync_refreshes_edited_file_on_read() {
    let repo = TempDir::new("git-sync-repo");
    let store = TempDir::new("git-sync-store");
    write_sample_repo(repo.path());

    // Initialize a git repository with an initial commit.
    assert!(
        Command::new("git")
            .args(["init", "-q"])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("git")
            .args(["config", "user.email", "test@example.com"])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("git")
            .args(["config", "user.name", "Test"])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("git")
            .args(["add", "."])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("git")
            .args(["-c", "commit.gpgsign=false", "commit", "-q", "-m", "init"])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );

    let idx = run_cli(repo.path(), store.path(), &["index"]);
    assert!(idx.status.success());

    // Edit src/auth.rs without running `munchrs index` again.
    fs::write(
        repo.path().join("src/auth.rs"),
        r#"pub fn verify_token(token: &str) -> bool { !token.is_empty() }
pub fn refresh_session(id: u64) -> u64 { id + 1 }
"#,
    )
    .unwrap();

    // `find` must automatically detect the dirty git file and index `refresh_session`.
    let find = run_cli(
        repo.path(),
        store.path(),
        &["find", "refresh_session", "--format", "json"],
    );
    assert!(
        find.status.success(),
        "find failed: {}",
        String::from_utf8_lossy(&find.stderr)
    );
    let val: serde_json::Value = serde_json::from_slice(&find.stdout).unwrap();
    assert_eq!(val["returned"], 1);
    assert_eq!(val["results"][0]["name"], "refresh_session");
}
