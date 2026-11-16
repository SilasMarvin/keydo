//! Which scope each token a server sends is drawn as: the standard token types, with the rules a
//! server's `semantic-tokens` table adds over them.

use std::collections::BTreeMap;

use gen_lsp_types::SemanticTokensLegend;
use keydo_core::syntax::scope::ScopeId;
use keydo_core::tui::widget::document::decoration::ScopeMerge;
use keydo_core::tui::widget::document::decoration::ScopeMerge::Refine;
use keydo_core::tui::widget::document::decoration::ScopeMerge::Replace;
use serde::Deserialize;
use serde::Deserializer;

/// The standard token types, the theme scope each is drawn as, and how it meets the grammar's
/// highlight. A broad claim refines what the grammar says; a definite one replaces it. Comments,
/// strings, numbers, regexps and operators are left out: a server's token spans the whole of one,
/// over the grammar's escapes, interpolations and injected text, and knows nothing more of it.
const STANDARD: &[(&str, &str, ScopeMerge)] = &[
    ("namespace", "namespace", Replace),
    ("type", "type", Replace),
    ("class", "type", Replace),
    ("struct", "type", Replace),
    ("interface", "type", Replace),
    ("enum", "type.enum", Replace),
    ("typeParameter", "type.parameter", Replace),
    ("parameter", "variable.parameter", Replace),
    ("variable", "variable", Refine),
    ("variable.readonly", "constant", Replace),
    ("property", "variable.other.member", Replace),
    ("event", "variable.other.member", Replace),
    ("enumMember", "type.enum.variant", Replace),
    ("function", "function", Refine),
    ("method", "function.method", Replace),
    ("macro", "function.macro", Replace),
    ("keyword", "keyword", Refine),
    ("modifier", "keyword.storage.modifier", Refine),
    ("decorator", "attribute", Replace),
    ("label", "label", Replace),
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
        let modifiers: Vec<String> = parts.map(str::to_string).collect();
        if modifiers.iter().any(String::is_empty) {
            return None;
        }
        Some(Self { token_type, modifiers })
    }
}

/// One selector and what its tokens are drawn as; `None` leaves them to the grammar.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Rule {
    selector: Selector,
    draw: Option<Scope>,
}

/// How one server's tokens are drawn. Of the rules a token matches, the one naming the most of
/// its modifiers wins, then one naming its type over `*`, then the later.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenRules {
    /// The standard rules, then the server's own.
    rules: Vec<Rule>,
}

impl Default for TokenRules {
    fn default() -> Self {
        let rules = STANDARD
            .iter()
            .map(|(selector, scope, merge)| Rule {
                selector: Selector::parse(selector).expect("a standard selector"),
                draw: Some(Scope { id: ScopeId::intern(scope), merge: *merge }),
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
            match read_draw(&value) {
                Ok(draw) => rules.rules.push(Rule { selector, draw }),
                Err(reason) => tracing::warn!("semantic-tokens: `{key}` {reason}; ignoring it"),
            }
        }
        rules
    }

    /// The token types to tell the server this client draws.
    pub fn token_types(&self) -> Vec<String> {
        let mut types: Vec<String> = Vec::new();
        for name in self.rules.iter().filter_map(|rule| rule.selector.token_type.as_ref()) {
            if !types.contains(name) {
                types.push(name.clone());
            }
        }
        types
    }

    /// The token modifiers to tell the server this client reads.
    pub fn token_modifiers(&self) -> Vec<String> {
        let mut modifiers: Vec<String> = Vec::new();
        for name in self.rules.iter().flat_map(|rule| &rule.selector.modifiers) {
            if !modifiers.contains(name) {
                modifiers.push(name.clone());
            }
        }
        modifiers
    }
}

/// A scope name, `{ scope, merge }`, or `false` for the grammar's.
fn read_draw(value: &toml::Value) -> Result<Option<Scope>, String> {
    let (scope, merge) = match value {
        toml::Value::Boolean(false) => return Ok(None),
        toml::Value::String(scope) => (scope.as_str(), Replace),
        toml::Value::Table(table) => {
            let Some(scope) = table.get("scope").and_then(toml::Value::as_str) else {
                return Err("has no `scope`".to_string());
            };
            let merge = match table.get("merge").map(toml::Value::as_str) {
                None | Some(Some("replace")) => Replace,
                Some(Some("refine")) => Refine,
                Some(_) => return Err("has a `merge` other than \"refine\" or \"replace\"".into()),
            };
            (scope, merge)
        }
        _ => return Err("is not a scope, a `{ scope, merge }` table, or `false`".to_string()),
    };
    if scope.is_empty() {
        return Err("names no scope".to_string());
    }
    Ok(Some(Scope { id: ScopeId::intern(scope), merge }))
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
                let mut ranked: Vec<((usize, bool, usize), Candidate)> = rules
                    .rules
                    .iter()
                    .enumerate()
                    .filter(|(_, rule)| rule.selector.token_type.as_ref().is_none_or(|t| t == name))
                    .filter_map(|(order, rule)| {
                        let modifiers = &rule.selector.modifiers;
                        // A modifier the server never sends cannot be matched.
                        let needs = modifiers
                            .iter()
                            .map(bit_of)
                            .try_fold(0u32, |needs, bit| Some(needs | 1 << bit?))?;
                        let rank = (modifiers.len(), rule.selector.token_type.is_some(), order);
                        Some((rank, Candidate { needs, draw: rule.draw }))
                    })
                    .collect();
                ranked.sort_by(|(a, _), (b, _)| b.cmp(a));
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
    fn a_standard_modifier_is_drawn() {
        let legend = legend(&TokenRules::default(), &["variable"], &["declaration", "readonly"]);

        assert_eq!(drawn(&legend, 0, 0b10), Some("constant"));
        assert_eq!(drawn(&legend, 0, 0b01), Some("variable"));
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

        assert_eq!(rules.rules.len(), TokenRules::default().rules.len() + 1);
    }

    #[test]
    fn the_client_says_it_understands_every_type_and_modifier_a_rule_names() {
        let rules = rules(r#""keyword.controlFlow" = "keyword.control""#);

        assert!(rules.token_types().contains(&"enumMember".to_string()));
        assert_eq!(rules.token_types().iter().filter(|name| *name == "keyword").count(), 1);
        assert_eq!(rules.token_modifiers(), ["readonly", "controlFlow"]);
    }
}
