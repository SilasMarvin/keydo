//! The abbreviations and what each stands for, in the order they were given.

use std::collections::HashMap;
use std::fmt;

use serde::Deserializer;
use serde::de::MapAccess;
use serde::de::Visitor;

/// Lean's abbreviations, from vscode-lean4; see `data/README.md`.
const LEAN: &str = include_str!("../../data/abbreviations.json");

/// Where a symbol puts the cursor once it goes in.
pub(crate) const CURSOR: &str = "$CURSOR";

#[derive(Debug, Clone, Default)]
pub(crate) struct Table {
    /// Order breaks ties between keys of one length.
    entries: Vec<(String, String)>,
    index: HashMap<String, usize>,
}

impl Table {
    pub(crate) fn lean() -> Self {
        let mut table = Self::default();
        let mut deserializer = serde_json::Deserializer::from_str(LEAN);
        let entries = deserializer
            .deserialize_map(Ordered)
            .expect("the vendored abbreviations are a JSON object of strings");
        table.extend(entries);
        table
    }

    /// Adds each entry after the rest; one whose key is already here replaces its symbol in place.
    pub(crate) fn extend(&mut self, entries: impl IntoIterator<Item = (String, String)>) {
        for (key, symbol) in entries {
            match self.index.get(&key) {
                Some(&at) => self.entries[at].1 = symbol,
                None => {
                    self.index.insert(key.clone(), self.entries.len());
                    self.entries.push((key, symbol));
                }
            }
        }
    }

    pub(crate) fn symbol(&self, key: &str) -> Option<&str> {
        self.index.get(key).map(|&at| self.entries[at].1.as_str())
    }

    pub(crate) fn any_starts_with(&self, prefix: &str) -> bool {
        self.entries.iter().any(|(key, _)| key.starts_with(prefix))
    }

    /// Whether `typed` names a symbol and begins no other key.
    pub(crate) fn is_unique_and_complete(&self, typed: &str) -> bool {
        self.symbol(typed).is_some()
            && self.entries.iter().filter(|(key, _)| key.starts_with(typed)).take(2).count() == 1
    }

    /// The text `typed` turns into: the symbol of the shortest key it begins, else that of its
    /// longest prefix that begins one followed by the rest of it; `None` when no prefix does.
    pub(crate) fn replacement(&self, typed: &str) -> Option<String> {
        let mut end = typed.len();
        while end > 0 {
            if let Some(symbol) = self.shortest_from(&typed[..end]) {
                return Some(format!("{symbol}{}", &typed[end..]));
            }
            end = typed[..end].char_indices().next_back().map_or(0, |(at, _)| at);
        }
        None
    }

    fn shortest_from(&self, prefix: &str) -> Option<&str> {
        let mut shortest: Option<&(String, String)> = None;
        for entry in self.entries.iter().filter(|(key, _)| key.starts_with(prefix)) {
            if shortest.is_none_or(|best| entry.0.chars().count() < best.0.chars().count()) {
                shortest = Some(entry);
            }
        }
        shortest.map(|(_, symbol)| symbol.as_str())
    }
}

/// A JSON object of strings as its entries in document order.
struct Ordered;

impl<'de> Visitor<'de> for Ordered {
    type Value = Vec<(String, String)>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("an object of abbreviations to symbols")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut entries = Vec::with_capacity(map.size_hint().unwrap_or(0));
        while let Some(entry) = map.next_entry()? {
            entries.push(entry);
        }
        Ok(entries)
    }
}

#[cfg(test)]
mod tests;
