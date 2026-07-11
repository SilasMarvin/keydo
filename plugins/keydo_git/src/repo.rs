//! gix helpers: repository discovery, branch name, and resolving a file's base-side blob
//! for each [`DiffBase`] variant. All blocking; call from a worker thread.

use std::collections::HashMap;
use std::path::Path;
use std::path::PathBuf;

use gix::ObjectId;
use gix::Repository;
use gix::Tree;
use gix::bstr::BString;
use gix::bstr::ByteSlice;
use gix::status::UntrackedFiles;
use gix::status::index_worktree::iter::Summary;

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
#[derive(Clone, Copy, PartialEq, Eq)]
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
            tracing::warn!("git status failed: {err}");
            return Vec::new();
        }
    };
    let iter = match platform.into_index_worktree_iter(Vec::<BString>::new()) {
        Ok(iter) => iter,
        Err(err) => {
            tracing::warn!("git status iter failed: {err}");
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
/// worker, and only when blame is toggled on.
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
        Ok(sig) => (sig.name.to_string(), relative_date(sig.time.seconds)),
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
    let elapsed = (now - unix_secs).max(0);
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
