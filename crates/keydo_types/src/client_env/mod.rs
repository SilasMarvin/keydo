use std::collections::BTreeMap;
use std::collections::btree_map;
use std::ffi::OsStr;
use std::ffi::OsString;
use std::fmt;

use serde::Deserialize;
use serde::Serialize;

/// The environment variables a client was started with.
///
/// They can hold secrets, so `Debug` shows only how many there are.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientEnv(BTreeMap<OsString, OsString>);

impl ClientEnv {
    pub fn get(&self, name: impl AsRef<OsStr>) -> Option<&OsStr> {
        self.0.get(name.as_ref()).map(OsString::as_os_str)
    }
}

impl<K: Into<OsString>, V: Into<OsString>> FromIterator<(K, V)> for ClientEnv {
    fn from_iter<I: IntoIterator<Item = (K, V)>>(vars: I) -> Self {
        Self(vars.into_iter().map(|(name, value)| (name.into(), value.into())).collect())
    }
}

impl<'a> IntoIterator for &'a ClientEnv {
    type Item = (&'a OsString, &'a OsString);
    type IntoIter = btree_map::Iter<'a, OsString, OsString>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl fmt::Debug for ClientEnv {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClientEnv").field("len", &self.0.len()).finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests;
