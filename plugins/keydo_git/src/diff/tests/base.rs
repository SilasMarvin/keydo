//! End-to-end resolution of each [`DiffBase`] against a real repo. Uses the `git` CLI only
//! to *build the fixture*; the code under test is pure `gix`. Skips when `git` is absent.

use std::path::Path;
use std::process::Command;

use super::super::*;

fn git(dir: &Path, args: &[&str]) -> bool {
    Command::new("git")
        .current_dir(dir)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .output()
        .map(|out| out.status.success())
        .unwrap_or(false)
}

#[test]
fn diff_base_resolves_head_index_and_rev() {
    let Ok(tmp) = tempfile::tempdir() else { return };
    let dir = tmp.path();
    if !git(dir, &["init", "-q"]) {
        return; // git not available ⇒ skip
    }
    git(dir, &["config", "user.email", "t@example.com"]);
    git(dir, &["config", "user.name", "Test"]);
    let file = dir.join("a.txt");
    std::fs::write(&file, "a\nb\nc\n").unwrap();
    git(dir, &["add", "."]);
    assert!(git(dir, &["commit", "-qm", "init"]), "commit should succeed");

    // HEAD base: buffer "a\nB\nc\n" vs committed "a\nb\nc\n" ⇒ one Modified hunk.
    let head = diff_for_path(&file, "a\nB\nc\n", &DiffBase::Head).unwrap();
    assert_eq!(head.len(), 1);
    assert_eq!(head[0].kind, HunkKind::Modified);

    // Rev base against HEAD is equivalent here.
    let rev = diff_for_path(&file, "a\nB\nc\n", &DiffBase::Rev("HEAD".into())).unwrap();
    assert_eq!(rev, head, "Rev(HEAD) must match the HEAD base");

    // Stage the B change so the index holds "a\nB\nc\n".
    std::fs::write(&file, "a\nB\nc\n").unwrap();
    git(dir, &["add", "a.txt"]);

    // Index base: the buffer adds a line on top of the staged content ⇒ one Added
    // hunk, and the already-staged B change is *not* reported.
    let index = diff_for_path(&file, "a\nB\nc\nd\n", &DiffBase::Index).unwrap();
    assert_eq!(index.len(), 1, "only the unstaged addition should show");
    assert_eq!(index[0].kind, HunkKind::Added);
}
