//! Which scope each token a server sends is drawn as: the standard token types, with the rules a
//! server's definition adds over them.

use std::cmp::Reverse;
use std::collections::HashSet;

use gen_lsp_types::SemanticTokensLegend;
use keydo_core::syntax::scope::ScopeId;
use keydo_core::tui::widget::document::decoration::ScopeMerge;
use keydo_core::tui::widget::document::decoration::ScopeMerge::Refine;
use keydo_core::tui::widget::document::decoration::ScopeMerge::Replace;

use crate::wire::capabilities::TokenNames;

/// Each standard selector, the scope it draws as and how, or `None` to leave it to the grammar.
const STANDARD: &[(&str, Option<(&str, ScopeMerge)>)] = &[
    ("namespace", Some(("namespace", Replace))),
    ("type", Some(("type", Replace))),
    ("class", Some(("type", Replace))),
    ("struct", Some(("type", Replace))),
    ("interface", Some(("type", Replace))),
    ("enum", Some(("type.enum", Replace))),
    ("typeParameter", Some(("type.parameter", Replace))),
    ("parameter", Some(("variable.parameter", Replace))),
    ("variable", Some(("variable", Refine))),
    // Servers mean different things by it: a constant, a `const` binding, a builtin literal.
    ("variable.readonly", None),
    ("property", Some(("variable.other.member", Replace))),
    ("event", Some(("variable.other.member", Replace))),
    ("enumMember", Some(("type.enum.variant", Replace))),
    ("function", Some(("function", Refine))),
    ("method", Some(("function.method", Replace))),
    ("macro", Some(("function.macro", Replace))),
    ("keyword", Some(("keyword", Refine))),
    ("modifier", Some(("keyword.storage.modifier", Refine))),
    ("decorator", Some(("attribute", Replace))),
    ("label", Some(("label", Replace))),
];

/// The scope a token is drawn as, and how it meets the grammar's highlight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Scope {
    pub id: ScopeId,
    pub merge: ScopeMerge,
}

/// Which tokens a rule is for: a type, or `*` for any, and modifiers they all carry.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Selector {
    token_type: Option<String>,
    modifiers: Vec<String>,
}

impl Selector {
    /// `type.modifier.modifier`, with `*` as the type for any.
    fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('.');
        let token_type = match parts.next()? {
            "" => return None,
            "*" => None,
            name => Some(name.to_string()),
        };
        let mut modifiers: Vec<String> = Vec::new();
        for modifier in parts {
            if modifier.is_empty() {
                return None;
            }
            if !modifiers.iter().any(|named| named == modifier) {
                modifiers.push(modifier.to_string());
            }
        }
        Some(Self { token_type, modifiers })
    }
}

/// One selector and what its tokens are drawn as; `None` leaves them to the grammar.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Rule {
    selector: Selector,
    draw: Option<Scope>,
    /// From the server's definition rather than the standard rules.
    from_server: bool,
}

/// How one server's semantic tokens are drawn: the standard token types, and the rules added here.
///
/// A rule is for a selector, a token type optionally followed by modifiers its tokens all carry,
/// with `*` for any type: `keyword`, `keyword.controlFlow`, `*.injected`. The server is told the
/// client reads every type and modifier a rule names, and only those.
///
/// Of the rules a token matches, the ones added here win over the standard ones; then the one
/// naming the most of its modifiers, then one naming its type over `*`, then the last added.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenRules {
    rules: Vec<Rule>,
    /// The first selector that did not read, for validation to report.
    unreadable: Option<String>,
}

impl Default for TokenRules {
    fn default() -> Self {
        let rules = STANDARD
            .iter()
            .map(|(selector, draw)| Rule {
                selector: Selector::parse(selector).expect("a standard selector"),
                draw: draw.map(|(scope, merge)| Scope { id: ScopeId::intern(scope), merge }),
                from_server: false,
            })
            .collect();
        Self { rules, unreadable: None }
    }
}

impl TokenRules {
    /// Draws `selector`'s tokens as `scope`, whatever the grammar says they are.
    pub fn draw(&mut self, selector: &str, scope: &str) -> &mut Self {
        self.rule(selector, Some(Scope { id: ScopeId::intern(scope), merge: Replace }))
    }

    /// Draws `selector`'s tokens as `scope`, unless the grammar's highlight is `scope` or one
    /// beneath it.
    pub fn refine(&mut self, selector: &str, scope: &str) -> &mut Self {
        self.rule(selector, Some(Scope { id: ScopeId::intern(scope), merge: Refine }))
    }

    /// Leaves `selector`'s tokens as the grammar draws them.
    pub fn leave(&mut self, selector: &str) -> &mut Self {
        self.rule(selector, None)
    }

    fn rule(&mut self, text: &str, draw: Option<Scope>) -> &mut Self {
        let Some(selector) = Selector::parse(text) else {
            self.unreadable.get_or_insert_with(|| text.to_owned());
            return self;
        };
        self.rules.retain(|rule| !rule.from_server || rule.selector != selector);
        self.rules.push(Rule { selector, draw, from_server: true });
        self
    }

    /// The first selector given that is not `type.modifier`.
    pub(crate) fn unreadable(&self) -> Option<&str> {
        self.unreadable.as_deref()
    }

    /// The token types and modifiers to tell the server this client reads.
    pub(crate) fn names(&self) -> TokenNames {
        let mut seen = HashSet::new();
        let types = self
            .rules
            .iter()
            .filter_map(|rule| rule.selector.token_type.as_deref())
            .filter(|name| seen.insert(*name))
            .map(str::to_string)
            .collect();
        let mut seen = HashSet::new();
        let modifiers = self
            .rules
            .iter()
            .flat_map(|rule| &rule.selector.modifiers)
            .filter(|name| seen.insert(name.as_str()))
            .cloned()
            .collect();
        TokenNames { types, modifiers }
    }
}

/// A rule as it applies to one token type of a server's legend.
#[derive(Debug, PartialEq, Eq)]
struct Candidate {
    /// The modifier bits a token needs for the rule to apply.
    needs: u32,
    draw: Option<Scope>,
}

/// A server's legend, read through its rules into what each type is drawn as.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Legend {
    /// For each token type, the rules that can apply to it, the winning first.
    by_type: Vec<Vec<Candidate>>,
}

impl Legend {
    pub fn read(legend: &SemanticTokensLegend, rules: &TokenRules) -> Self {
        let bit_of = |modifier: &String| {
            legend
                .token_modifiers
                .iter()
                .position(|name| name == modifier)
                .and_then(|bit| u32::try_from(bit).ok())
                .filter(|bit| *bit < u32::BITS)
        };
        let by_type = legend
            .token_types
            .iter()
            .map(|name| {
                let mut ranked: Vec<((bool, u32, bool, usize), Candidate)> = rules
                    .rules
                    .iter()
                    .enumerate()
                    .filter(|(_, rule)| rule.selector.token_type.as_ref().is_none_or(|t| t == name))
                    .filter_map(|(order, rule)| {
                        // A modifier the server never sends cannot be matched.
                        let needs = rule
                            .selector
                            .modifiers
                            .iter()
                            .map(bit_of)
                            .try_fold(0u32, |needs, bit| Some(needs | 1 << bit?))?;
                        let typed = rule.selector.token_type.is_some();
                        let rank = (rule.from_server, needs.count_ones(), typed, order);
                        Some((rank, Candidate { needs, draw: rule.draw }))
                    })
                    .collect();
                ranked.sort_by_key(|(rank, _)| Reverse(*rank));
                ranked.into_iter().map(|(_, candidate)| candidate).collect()
            })
            .collect();
        Self { by_type }
    }

    /// What a token of `token_type` carrying `modifiers` is drawn as, if anything.
    pub fn scope(&self, token_type: u32, modifiers: u32) -> Option<Scope> {
        self.by_type
            .get(token_type as usize)?
            .iter()
            .find(|candidate| modifiers & candidate.needs == candidate.needs)?
            .draw
    }
}

#[cfg(test)]
mod tests;
