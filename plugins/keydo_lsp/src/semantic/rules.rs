//! Which scope each token a server sends is drawn as: the standard token types, with the rules a
//! server's `semantic-tokens` table adds over them.

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::collections::HashSet;

use gen_lsp_types::SemanticTokensLegend;
use keydo_core::syntax::scope::ScopeId;
use keydo_core::tui::widget::document::decoration::ScopeMerge;
use keydo_core::tui::widget::document::decoration::ScopeMerge::Refine;
use keydo_core::tui::widget::document::decoration::ScopeMerge::Replace;
use serde::Deserialize;
use serde::Deserializer;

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
pub struct Scope {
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
    /// From the server's table rather than the standard rules.
    from_server: bool,
}

/// How one server's tokens are drawn. Of the rules a token matches, the server's own win over
/// the standard ones; then the one naming the most of its modifiers, then one naming its type
/// over `*`, then the one whose key sorts last.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenRules {
    rules: Vec<Rule>,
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
        Self { rules }
    }
}

impl TokenRules {
    /// The standard rules with `table`'s over them, leaving out an entry that does not read.
    fn with(table: BTreeMap<String, toml::Value>) -> Self {
        let mut rules = Self::default();
        for (key, value) in table {
            let Some(selector) = Selector::parse(&key) else {
                tracing::warn!("semantic-tokens: `{key}` is not `type.modifier`; ignoring it");
                continue;
            };
            match read_draw(value) {
                Ok(draw) => rules.rules.push(Rule { selector, draw, from_server: true }),
                Err(reason) => tracing::warn!("semantic-tokens: `{key}` {reason}; ignoring it"),
            }
        }
        rules
    }

    /// The token types and modifiers to tell the server this client reads.
    pub fn names(&self) -> TokenNames {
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

/// A `{ scope, merge }` entry.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DrawTable {
    scope: String,
    #[serde(default = "replace")]
    merge: ScopeMerge,
}

fn replace() -> ScopeMerge {
    Replace
}

/// A scope name, `{ scope, merge }`, or `false` for the grammar's.
fn read_draw(value: toml::Value) -> Result<Option<Scope>, String> {
    let DrawTable { scope, merge } = match value {
        toml::Value::Boolean(false) => return Ok(None),
        toml::Value::String(scope) => DrawTable { scope, merge: Replace },
        table @ toml::Value::Table(_) => table.try_into().map_err(|error| format!("{error}"))?,
        _ => return Err("is not a scope, a `{ scope, merge }` table, or `false`".to_string()),
    };
    if scope.is_empty() {
        return Err("names no scope".to_string());
    }
    Ok(Some(Scope { id: ScopeId::intern(&scope), merge }))
}

impl<'de> Deserialize<'de> for TokenRules {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Self::with(BTreeMap::deserialize(deserializer)?))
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
pub struct Legend {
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
mod tests {
    use super::*;

    fn rules(table: &str) -> TokenRules {
        toml::from_str(table).expect("valid toml")
    }

    fn legend(rules: &TokenRules, types: &[&str], modifiers: &[&str]) -> Legend {
        let legend = SemanticTokensLegend {
            token_types: types.iter().map(|name| (*name).to_string()).collect(),
            token_modifiers: modifiers.iter().map(|name| (*name).to_string()).collect(),
        };
        Legend::read(&legend, rules)
    }

    fn drawn(legend: &Legend, token_type: u32, modifiers: u32) -> Option<&'static str> {
        legend.scope(token_type, modifiers).map(|scope| scope.id.name())
    }

    #[test]
    fn the_standard_types_are_drawn_and_the_rest_left_to_the_grammar() {
        let legend = legend(&TokenRules::default(), &["keyword", "comment", "builtinType"], &[]);

        assert_eq!(drawn(&legend, 0, 0), Some("keyword"));
        assert_eq!(drawn(&legend, 1, 0), None, "comments are the grammar's");
        assert_eq!(drawn(&legend, 2, 0), None, "a server's own type, unconfigured");
        assert_eq!(drawn(&legend, 3, 0), None, "a type past the legend");
    }

    #[test]
    fn a_broad_type_refines_the_grammar_and_a_definite_one_replaces_it() {
        let legend = legend(&TokenRules::default(), &["keyword", "struct"], &[]);

        assert_eq!(legend.scope(0, 0).map(|scope| scope.merge), Some(Refine));
        assert_eq!(legend.scope(1, 0).map(|scope| scope.merge), Some(Replace));
    }

    #[test]
    fn a_server_draws_its_own_types_as_its_table_says() {
        let rules = rules(
            r#"
            builtinType = "type.builtin"
            lifetime = { scope = "label", merge = "refine" }
            "#,
        );
        let legend = legend(&rules, &["builtinType", "lifetime"], &[]);

        assert_eq!(drawn(&legend, 0, 0), Some("type.builtin"));
        assert_eq!(legend.scope(0, 0).map(|scope| scope.merge), Some(Replace), "by default");
        assert_eq!(legend.scope(1, 0).map(|scope| scope.merge), Some(Refine));
    }

    #[test]
    fn a_server_overrides_a_standard_type() {
        let rules = rules(r#"variable = false"#);
        let legend = legend(&rules, &["variable", "function"], &[]);

        assert_eq!(drawn(&legend, 0, 0), None);
        assert_eq!(drawn(&legend, 1, 0), Some("function"), "the rest stand");
    }

    #[test]
    fn the_rule_naming_the_most_modifiers_wins() {
        let rules = rules(
            r#"
            "keyword.controlFlow" = { scope = "keyword.control", merge = "refine" }
            "*.injected" = false
            "#,
        );
        let legend = legend(&rules, &["keyword", "function"], &["controlFlow", "injected"]);

        assert_eq!(drawn(&legend, 0, 0b00), Some("keyword"));
        assert_eq!(drawn(&legend, 0, 0b01), Some("keyword.control"));
        assert_eq!(drawn(&legend, 1, 0b10), None, "any injected token");
        assert_eq!(drawn(&legend, 1, 0b01), Some("function"), "only keywords are control flow");
    }

    #[test]
    fn of_rules_naming_as_many_modifiers_one_naming_the_type_wins() {
        let rules = rules(
            r#"
            "*.static" = "constant"
            "variable.static" = "variable.builtin"
            "#,
        );
        let legend = legend(&rules, &["variable", "property"], &["static"]);

        assert_eq!(drawn(&legend, 0, 0b1), Some("variable.builtin"));
        assert_eq!(drawn(&legend, 1, 0b1), Some("constant"));
    }

    #[test]
    fn a_readonly_variable_is_left_to_the_grammar() {
        let legend = legend(&TokenRules::default(), &["variable"], &["declaration", "readonly"]);

        assert_eq!(drawn(&legend, 0, 0b10), None);
        assert_eq!(drawn(&legend, 0, 0b01), Some("variable"));
    }

    #[test]
    fn a_server_rule_wins_over_a_standard_one_naming_more_modifiers() {
        let rules = rules(
            r#"
            variable = "variable.other"
            "*.injected" = false
            "#,
        );
        let legend = legend(&rules, &["variable", "keyword"], &["readonly", "injected"]);

        assert_eq!(drawn(&legend, 0, 0b01), Some("variable.other"));
        assert_eq!(drawn(&legend, 1, 0b10), None);
        assert_eq!(drawn(&legend, 0, 0b11), None, "the server's rule naming more modifiers");
    }

    #[test]
    fn a_modifier_named_twice_counts_once() {
        let rules = rules(
            r#"
            "keyword.a.a" = "keyword.control"
            "keyword.b" = "keyword.operator"
            "#,
        );
        let legend = legend(&rules, &["keyword"], &["a", "b"]);

        assert_eq!(drawn(&legend, 0, 0b11), Some("keyword.operator"), "the key sorting last");
    }

    #[test]
    fn a_modifier_past_the_first_thirty_two_is_never_matched() {
        let rules = rules(r#""function.last" = "function.builtin""#);
        let mut modifiers: Vec<String> = (0..32).map(|bit| format!("m{bit}")).collect();
        modifiers.push("last".to_string());
        let modifiers: Vec<&str> = modifiers.iter().map(String::as_str).collect();
        let legend = legend(&rules, &["function"], &modifiers);

        assert_eq!(drawn(&legend, 0, u32::MAX), Some("function"));
    }

    #[test]
    fn a_rule_on_a_modifier_the_server_never_sends_does_not_apply() {
        let rules = rules(r#""function.unsafe" = "keyword""#);
        let legend = legend(&rules, &["function"], &[]);

        assert_eq!(drawn(&legend, 0, 0), Some("function"));
    }

    #[test]
    fn an_entry_that_does_not_read_is_left_out() {
        let rules = rules(
            r#"
            "builtinType." = "type"
            lifetime = true
            union = { merge = "refine" }
            static = { scope = "constant", merge = "sometimes" }
            const = "constant"
            "#,
        );

        let legend = legend(&rules, &["const", "builtinType", "lifetime", "union", "static"], &[]);

        assert_eq!(drawn(&legend, 0, 0), Some("constant"));
        for token_type in 1..5 {
            assert_eq!(drawn(&legend, token_type, 0), None);
        }
    }

    #[test]
    fn the_client_says_it_understands_every_type_and_modifier_a_rule_names() {
        let names = rules(r#""keyword.controlFlow" = "keyword.control""#).names();

        assert!(names.types.contains(&"enumMember".to_string()));
        assert_eq!(names.types.iter().filter(|name| *name == "keyword").count(), 1);
        assert_eq!(names.modifiers, ["readonly", "controlFlow"]);
    }
}
