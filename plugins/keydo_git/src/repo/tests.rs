use std::path::Path;
use std::process::Command;

use super::*;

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
fn blame_reads_the_author_date_and_groups_contiguous_lines() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    if !git(dir, &["init", "-q"]) {
        return;
    }
    assert!(git(dir, &["config", "user.email", "t@example.com"]));
    assert!(git(dir, &["config", "user.name", "Test"]));
    let path = dir.join("a.txt");
    std::fs::write(&path, "first\nsecond\n").unwrap();
    assert!(git(dir, &["add", "a.txt"]));
    assert!(git(dir, &["commit", "-qm", "initial", "--date=2000-01-01T00:00:00Z"]));

    let lines = blame_for_path(&path).unwrap();
    assert_eq!(lines.len(), 2);
    let first = lines[0].as_ref().unwrap();
    assert_eq!(first.author, "Test");
    assert_eq!(first.summary, "initial");
    assert!(first.date.ends_with('y'));
    assert!(lines[1].is_none());
}

#[test]
fn a_change_inside_a_directory_does_not_drag_in_its_unchanged_siblings() {
    let Ok(tmp) = tempfile::tempdir() else { return };
    let dir = tmp.path();
    if !git(dir, &["init", "-q"]) {
        return; // git not available ⇒ skip
    }
    git(dir, &["config", "user.email", "t@example.com"]);
    git(dir, &["config", "user.name", "Test"]);

    // One file that changes, plus siblings that don't.
    std::fs::create_dir_all(dir.join("nested/deep")).unwrap();
    std::fs::write(dir.join("nested/deep/changed.txt"), "before\n").unwrap();
    std::fs::write(dir.join("nested/deep/untouched.txt"), "same\n").unwrap();
    std::fs::write(dir.join("nested/sibling.txt"), "same\n").unwrap();
    git(dir, &["add", "."]);
    assert!(git(dir, &["commit", "-qm", "first"]), "first commit");

    std::fs::write(dir.join("nested/deep/changed.txt"), "after\n").unwrap();
    git(dir, &["add", "."]);
    assert!(git(dir, &["commit", "-qm", "second"]), "second commit");

    // The tree diff also reports `nested` and `nested/deep` as changed trees; expanding
    // those would list everything beneath them.
    let files = changed_files_against(dir, &DiffBase::Rev("HEAD~1".into()));
    let rels: Vec<&str> = files.iter().map(|file| file.rel.as_str()).collect();
    assert_eq!(rels, ["nested/deep/changed.txt"], "only the changed blob");
}

#[test]
fn base_aware_enumeration_lists_committed_changes_on_a_clean_worktree() {
    let Ok(tmp) = tempfile::tempdir() else { return };
    let dir = tmp.path();
    if !git(dir, &["init", "-q"]) {
        return; // git not available ⇒ skip
    }
    git(dir, &["config", "user.email", "t@example.com"]);
    git(dir, &["config", "user.name", "Test"]);

    std::fs::write(dir.join("a.txt"), "a\nb\nc\n").unwrap();
    git(dir, &["add", "."]);
    assert!(git(dir, &["commit", "-qm", "first"]), "first commit");
    // Second commit modifies a.txt; the worktree is left clean at HEAD afterwards.
    std::fs::write(dir.join("a.txt"), "a\nB\nc\n").unwrap();
    git(dir, &["add", "."]);
    assert!(git(dir, &["commit", "-qm", "second"]), "second commit");

    // Working-tree status sees nothing (clean tree) — the old picker source.
    assert!(changed_files(dir).is_empty(), "clean worktree ⇒ no working-tree changes");

    // vs HEAD~1: the file committed in HEAD must be listed, matching `git diff HEAD~1`.
    let against = changed_files_against(dir, &DiffBase::Rev("HEAD~1".into()));
    assert_eq!(against.len(), 1, "HEAD~1 must surface the committed change, got {against:?}");
    assert_eq!(against[0].rel, "a.txt");

    // vs HEAD (default): still nothing — a clean worktree has no changes against HEAD.
    assert!(
        changed_files_against(dir, &DiffBase::Head).is_empty(),
        "clean worktree vs HEAD ⇒ empty, same as the working-tree status"
    );
}

#[test]
fn a_wholly_new_directory_is_listed_as_its_files_not_the_directory() {
    let Ok(tmp) = tempfile::tempdir() else { return };
    let dir = tmp.path();
    if !git(dir, &["init", "-q"]) {
        return;
    }
    git(dir, &["config", "user.email", "t@example.com"]);
    git(dir, &["config", "user.name", "Test"]);

    std::fs::write(dir.join("root.txt"), "seed\n").unwrap();
    git(dir, &["add", "."]);
    assert!(git(dir, &["commit", "-qm", "first"]), "first commit");

    // A second commit introduces an entirely new directory. The tree diff reports this as
    // one *tree* entry; the enumeration must recurse it into the two blobs inside.
    std::fs::create_dir_all(dir.join("sub/nested")).unwrap();
    std::fs::write(dir.join("sub/a.txt"), "a\n").unwrap();
    std::fs::write(dir.join("sub/nested/b.txt"), "b\n").unwrap();
    git(dir, &["add", "."]);
    assert!(git(dir, &["commit", "-qm", "add dir"]), "second commit");

    let against = changed_files_against(dir, &DiffBase::Rev("HEAD~1".into()));
    let mut rels: Vec<&str> = against.iter().map(|f| f.rel.as_str()).collect();
    rels.sort_unstable();
    assert_eq!(
        rels,
        vec!["sub/a.txt", "sub/nested/b.txt"],
        "the new directory must expand to its files, not appear as a directory: {against:?}"
    );
    assert!(
        against.iter().all(|f| f.kind == ChangeKind::Added),
        "files in a newly-added directory are additions"
    );
}
