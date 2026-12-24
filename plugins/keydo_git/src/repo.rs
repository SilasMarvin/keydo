//! gix helpers: repository discovery, branch name, and resolving a file's base-side blob
//! for each [`DiffBase`] variant. All blocking; call from a worker thread.

use std::collections::HashMap;
use std::path::Path;
use std::path::PathBuf;

use gix::ObjectId;
use gix::Repository;
use gix::Tree;
use gix::bstr::BStr;
use gix::bstr::BString;
use gix::bstr::ByteSlice;
use gix::object::tree::diff::ChangeDetached;
use gix::status::UntrackedFiles;
use gix::status::index_worktree::iter::Summary;
use keydo_stdx::error::with_causes;

use crate::diff::DiffBase;

/// Resolve the short branch name for the repository containing `path`. Returns `None`
/// outside a repo or on a detached HEAD.
pub fn branch_for_path(path: &Path) -> Option<String> {
    let dir = path.parent().unwrap_or(path);
    let repo = gix::discover(dir).ok()?;
    let name = repo.head_name().ok()??;
    Some(name.shorten().to_string())
}

/// The base-side bytes of a file, or why they're unavailable.
pub enum BaseBlob {
    /// The file isn't in the base ⇒ treat every line as an addition.
    NotPresent,
    /// The base's version of the file.
    Bytes(Vec<u8>),
    /// The base couldn't be resolved (bad rev, unreadable object) ⇒ skip the diff.
    Unresolvable,
}

/// Look up the base-side blob for `rel` (a path relative to the work dir) under `base`.
pub fn old_bytes_for_base(repo: &Repository, base: &DiffBase, rel: &Path) -> BaseBlob {
    match base {
        DiffBase::Head => match repo.head_commit() {
            // An unborn HEAD has no blob ⇒ the whole file is new.
            Err(_) => BaseBlob::NotPresent,
            Ok(commit) => match commit.tree() {
                Ok(tree) => blob_from_tree(tree, rel),
                Err(_) => BaseBlob::Unresolvable,
            },
        },
        DiffBase::Rev(spec) => match tree_at_rev(repo, spec) {
            Some(tree) => blob_from_tree(tree, rel),
            None => BaseBlob::Unresolvable,
        },
        DiffBase::Branch(name) => match branch_merge_base_tree(repo, name) {
            Some(tree) => blob_from_tree(tree, rel),
            None => BaseBlob::Unresolvable,
        },
        DiffBase::Index => blob_from_index(repo, rel),
    }
}

/// The tree of the commit an arbitrary revision resolves to.
fn tree_at_rev<'repo>(repo: &'repo Repository, spec: &str) -> Option<Tree<'repo>> {
    repo.rev_parse_single(spec).ok()?.object().ok()?.peel_to_tree().ok()
}

/// The tree of `merge_base(HEAD, <branch>)` — the point this branch diverged from `branch`.
fn branch_merge_base_tree<'repo>(repo: &'repo Repository, branch: &str) -> Option<Tree<'repo>> {
    let head = repo.head_id().ok()?;
    let other = repo.rev_parse_single(branch).ok()?;
    let base = repo.merge_base(head.detach(), other.detach()).ok()?;
    base.object().ok()?.peel_to_tree().ok()
}

fn blob_from_tree(tree: Tree<'_>, rel: &Path) -> BaseBlob {
    match tree.lookup_entry_by_path(rel) {
        Ok(Some(entry)) => match entry.object() {
            Ok(obj) => BaseBlob::Bytes(obj.detach().data),
            Err(_) => BaseBlob::Unresolvable,
        },
        Ok(None) => BaseBlob::NotPresent,
        Err(_) => BaseBlob::Unresolvable,
    }
}

/// How a worktree file changed relative to the index/HEAD.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
    Renamed,
    Conflict,
}

impl ChangeKind {
    /// A one-letter status code, git-porcelain style.
    pub fn code(self) -> char {
        match self {
            ChangeKind::Added => 'A',
            ChangeKind::Modified => 'M',
            ChangeKind::Deleted => 'D',
            ChangeKind::Renamed => 'R',
            ChangeKind::Conflict => 'U',
        }
    }
}

/// One changed file in the working tree.
#[derive(Debug)]
pub struct ChangedFile {
    /// Absolute path, for opening.
    pub path: PathBuf,
    /// Repo-relative path, for display/filtering.
    pub rel: String,
    pub kind: ChangeKind,
}

/// The working-tree changes for the repo containing `root` — unstaged modifications plus
/// untracked files (the standard "changed files" view). Blocking; call from a worker.
pub fn changed_files(root: &Path) -> Vec<ChangedFile> {
    let Ok(repo) = gix::discover(root) else {
        return Vec::new();
    };
    let Some(workdir) = repo.workdir().map(Path::to_path_buf) else {
        return Vec::new();
    };
    let platform = match repo.status(gix::progress::Discard) {
        Ok(platform) => platform.untracked_files(UntrackedFiles::Files),
        Err(err) => {
            tracing::warn!("Could not read the git status: {}", with_causes(&err));
            return Vec::new();
        }
    };
    let iter = match platform.into_index_worktree_iter(Vec::<BString>::new()) {
        Ok(iter) => iter,
        Err(err) => {
            tracing::warn!("Could not walk the git status: {}", with_causes(&err));
            return Vec::new();
        }
    };

    let mut out = Vec::new();
    for item in iter {
        let Ok(item) = item else { continue };
        let Some(summary) = item.summary() else { continue };
        let kind = match summary {
            Summary::Added | Summary::IntentToAdd | Summary::Copied => ChangeKind::Added,
            Summary::Modified | Summary::TypeChange => ChangeKind::Modified,
            Summary::Removed => ChangeKind::Deleted,
            Summary::Renamed => ChangeKind::Renamed,
            Summary::Conflict => ChangeKind::Conflict,
        };
        let rela = item.rela_path();
        let rel = rela.to_str_lossy().into_owned();
        let path = workdir.join(gix::path::from_bstr(rela).as_ref());
        out.push(ChangedFile { path, rel, kind });
    }
    out.sort_by(|a, b| a.rel.cmp(&b.rel));
    out
}

/// The files that differ between `base` and the working tree — the set the pickers should
/// list when comparing against `base`. It is the union of the working-tree status
/// (unstaged + untracked, via [`changed_files`]) and, for a *tree* base (`Rev`/`Branch`),
/// the files that changed between the base's tree and `HEAD` — the committed changes the
/// working-tree status can't see. This is what makes `keydo_git.open_hunks HEAD~1` list the
/// files `git diff HEAD~1` shows, not just the currently-dirty ones.
///
/// `Head`/`Index` need no tree pass: their file set *is* the working-tree status (nothing is
/// committed between them and `HEAD`). One known gap: a file staged via the CLI but clean in
/// the worktree isn't listed (the plugin has no staging surface of its own). Blocking.
pub fn changed_files_against(root: &Path, base: &DiffBase) -> Vec<ChangedFile> {
    let mut out = changed_files(root);
    if matches!(base, DiffBase::Rev(_) | DiffBase::Branch(_))
        && let Some(extra) = committed_changes_vs_base(root, base)
    {
        let mut seen: std::collections::HashSet<String> =
            out.iter().map(|file| file.rel.clone()).collect();
        for file in extra {
            if seen.insert(file.rel.clone()) {
                out.push(file);
            }
        }
        out.sort_by(|a, b| a.rel.cmp(&b.rel));
    }
    out
}

/// The tree a [`DiffBase`] resolves to, for whole-tree comparisons. `Index` has no tree.
fn tree_for_base<'repo>(repo: &'repo Repository, base: &DiffBase) -> Option<Tree<'repo>> {
    match base {
        DiffBase::Head => repo.head_commit().ok()?.tree().ok(),
        DiffBase::Rev(spec) => tree_at_rev(repo, spec),
        DiffBase::Branch(name) => branch_merge_base_tree(repo, name),
        DiffBase::Index => None,
    }
}

/// Files changed between `base`'s tree and `HEAD`'s tree (committed changes only). Kinds are
/// read new-vs-old (an addition = present at `HEAD`, absent in `base`), so they describe the
/// change as seen from the working tree. `None` when the repo, `HEAD`, or base won't resolve.
///
/// The diff recurses, so every changed blob arrives under its full path — including files
/// inside a wholly-new directory. It also emits a tree entry per directory it walked through,
/// which is always a parent of blobs already reported. Those are skipped: expanding a
/// modified directory would list every unchanged file sitting next to the changed one.
fn committed_changes_vs_base(root: &Path, base: &DiffBase) -> Option<Vec<ChangedFile>> {
    let repo = gix::discover(root).ok()?;
    let workdir = repo.workdir().map(Path::to_path_buf)?;
    let base_tree = tree_for_base(&repo, base)?;
    let head_tree = repo.head_commit().ok()?.tree().ok()?;
    let changes = repo.diff_tree_to_tree(Some(&base_tree), Some(&head_tree), None).ok()?;

    let mut out = Vec::new();
    for change in changes {
        let (location, entry_mode, kind) = match change {
            ChangeDetached::Addition { location, entry_mode, .. } => {
                (location, entry_mode, ChangeKind::Added)
            }
            ChangeDetached::Deletion { location, entry_mode, .. } => {
                (location, entry_mode, ChangeKind::Deleted)
            }
            ChangeDetached::Modification { location, entry_mode, .. } => {
                (location, entry_mode, ChangeKind::Modified)
            }
            ChangeDetached::Rewrite { location, entry_mode, .. } => {
                (location, entry_mode, ChangeKind::Renamed)
            }
        };
        if entry_mode.is_blob_or_symlink() {
            push_changed_file(&workdir, location.as_bstr(), kind, &mut out);
        }
        // Trees are parents of blobs we already have; submodules have no worktree file.
    }
    Some(out)
}

/// Push one changed file, mapping a repo-relative path (`rel`) to its absolute worktree path.
fn push_changed_file(workdir: &Path, rel: &BStr, kind: ChangeKind, out: &mut Vec<ChangedFile>) {
    let path = workdir.join(gix::path::from_bstr(rel).as_ref());
    out.push(ChangedFile { path, rel: rel.to_str_lossy().into_owned(), kind });
}

/// Whether the working tree has uncommitted changes. Blocking.
pub fn is_dirty(root: &Path) -> bool {
    gix::discover(root).ok().and_then(|repo| repo.is_dirty().ok()).unwrap_or(false)
}

/// One commit's blame metadata for a run of lines.
#[derive(Clone)]
pub struct BlameLineInfo {
    pub author: String,
    /// Relative age, GitHub-style (`3w`, `2mo`).
    pub date: String,
    pub summary: String,
}

/// Per-line blame for `path`, indexed by 0-based line of the *committed* (HEAD) file.
/// `Some` only on the first line of each commit run — continuation lines within a run are
/// `None` so the gutter renders GitHub-style grouped blocks. `None` return ⇒ outside a
/// repo, an unborn HEAD, or blame failed. Blame is against HEAD, so on a dirty buffer the
/// line mapping drifts for locally-changed regions. Blocking (traverses history); call on a
/// worker, and only when blame is turned on.
pub fn blame_for_path(path: &Path) -> Option<Vec<Option<BlameLineInfo>>> {
    let dir = path.parent().unwrap_or(path);
    let repo = gix::discover(dir).ok()?;
    let workdir = repo.workdir()?;
    let rel = path.strip_prefix(workdir).ok()?;
    let rel = gix::path::into_bstr(rel);

    let suspect = repo.head_id().ok()?.detach();
    let cache = repo.commit_graph().ok();
    let mut resource_cache = repo
        .diff_resource_cache(gix::diff::blob::pipeline::Mode::ToGit, Default::default())
        .ok()?;

    let outcome = gix::blame::file(
        &repo.objects,
        suspect,
        cache,
        &mut resource_cache,
        rel.as_ref(),
        gix::blame::Options::default(),
    )
    .ok()?;

    let total = outcome
        .entries
        .iter()
        .map(|entry| entry.start_in_blamed_file as usize + entry.len.get() as usize)
        .max()
        .unwrap_or(0);
    let mut lines: Vec<Option<BlameLineInfo>> =
        std::iter::repeat_with(|| None).take(total).collect();

    // Resolve each commit's metadata once, not per entry.
    let mut meta: HashMap<ObjectId, BlameLineInfo> = HashMap::new();
    for entry in &outcome.entries {
        let info = meta
            .entry(entry.commit_id)
            .or_insert_with(|| blame_commit_info(&repo, entry.commit_id))
            .clone();
        if let Some(slot) = lines.get_mut(entry.start_in_blamed_file as usize) {
            *slot = Some(info);
        }
    }
    Some(lines)
}

fn blame_commit_info(repo: &Repository, id: ObjectId) -> BlameLineInfo {
    let Ok(commit) = repo.find_commit(id) else {
        return BlameLineInfo {
            author: String::new(),
            date: String::new(),
            summary: String::new(),
        };
    };
    let summary = commit.message().map(|m| m.summary().to_string()).unwrap_or_default();
    let (author, date) = match commit.author() {
        Ok(sig) => {
            let date = sig.time().map(|time| relative_date(time.seconds)).unwrap_or_default();
            (sig.name.to_string(), date)
        }
        Err(_) => (String::new(), String::new()),
    };
    BlameLineInfo { author, date, summary }
}

/// A coarse, GitHub-style relative age from a unix timestamp.
fn relative_date(unix_secs: i64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|dur| dur.as_secs() as i64)
        .unwrap_or(0);
    let elapsed = now.saturating_sub(unix_secs);
    const DAY: i64 = 86_400;
    match elapsed {
        _ if elapsed < 60 => "now".to_string(),
        _ if elapsed < 3600 => format!("{}m", elapsed / 60),
        _ if elapsed < DAY => format!("{}h", elapsed / 3600),
        _ if elapsed < 7 * DAY => format!("{}d", elapsed / DAY),
        _ if elapsed < 30 * DAY => format!("{}w", elapsed / (7 * DAY)),
        _ if elapsed < 365 * DAY => format!("{}mo", elapsed / (30 * DAY)),
        _ => format!("{}y", elapsed / (365 * DAY)),
    }
}

fn blob_from_index(repo: &Repository, rel: &Path) -> BaseBlob {
    let Ok(index) = repo.open_index() else {
        return BaseBlob::NotPresent;
    };
    let rel = gix::path::into_bstr(rel);
    match index.entry_by_path(rel.as_ref()) {
        // Not staged ⇒ the whole file is an unstaged addition.
        None => BaseBlob::NotPresent,
        Some(entry) => match repo.find_object(entry.id) {
            Ok(obj) => BaseBlob::Bytes(obj.detach().data),
            Err(_) => BaseBlob::Unresolvable,
        },
    }
}

/// Enumeration parity with `git diff <rev>`: the pickers must list files that changed in a
/// commit even when the working tree is clean (the bug that made `keydo_git.open_hunks HEAD~1`
/// show nothing). Builds the fixture with the `git` CLI; skips when `git` is absent.
#[cfg(test)]
mod enumerate_tests {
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
}
