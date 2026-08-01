use std::path::PathBuf;

use ahash::AHashMap;

#[derive(Debug, Clone)]
pub struct WorkspaceSnapshot<'a> {
    active_root: PathBuf,
    roots: &'a AHashMap<PathBuf, PathBuf>,
}

impl<'a> WorkspaceSnapshot<'a> {
    pub fn new(active_root: PathBuf, roots: &'a AHashMap<PathBuf, PathBuf>) -> Self {
        Self { active_root, roots }
    }

    pub fn active_root(&self) -> &PathBuf {
        &self.active_root
    }

    pub fn roots(&self) -> &'a AHashMap<PathBuf, PathBuf> {
        self.roots
    }
}
