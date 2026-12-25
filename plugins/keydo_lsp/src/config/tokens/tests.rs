use super::*;

fn rules(add: impl FnOnce(&mut TokenRules) -> &mut TokenRules) -> TokenRules {
    let mut rules = TokenRules::default();
    add(&mut rules);
    rules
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
    let rules =
        rules(|rules| rules.draw("builtinType", "type.builtin").refine("lifetime", "label"));
    let legend = legend(&rules, &["builtinType", "lifetime"], &[]);

    assert_eq!(drawn(&legend, 0, 0), Some("type.builtin"));
    assert_eq!(legend.scope(0, 0).map(|scope| scope.merge), Some(Replace), "by default");
    assert_eq!(legend.scope(1, 0).map(|scope| scope.merge), Some(Refine));
}

#[test]
fn a_server_overrides_a_standard_type() {
    let rules = rules(|rules| rules.leave("variable"));
    let legend = legend(&rules, &["variable", "function"], &[]);

    assert_eq!(drawn(&legend, 0, 0), None);
    assert_eq!(drawn(&legend, 1, 0), Some("function"), "the rest stand");
}

#[test]
fn the_rule_naming_the_most_modifiers_wins() {
    let rules =
        rules(|rules| rules.refine("keyword.controlFlow", "keyword.control").leave("*.injected"));
    let legend = legend(&rules, &["keyword", "function"], &["controlFlow", "injected"]);

    assert_eq!(drawn(&legend, 0, 0b00), Some("keyword"));
    assert_eq!(drawn(&legend, 0, 0b01), Some("keyword.control"));
    assert_eq!(drawn(&legend, 1, 0b10), None, "any injected token");
    assert_eq!(drawn(&legend, 1, 0b01), Some("function"), "only keywords are control flow");
}

#[test]
fn of_rules_naming_as_many_modifiers_one_naming_the_type_wins() {
    let rules = rules(|rules| {
        rules.draw("*.static", "constant").draw("variable.static", "variable.builtin")
    });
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
    let rules = rules(|rules| rules.draw("variable", "variable.other").leave("*.injected"));
    let legend = legend(&rules, &["variable", "keyword"], &["readonly", "injected"]);

    assert_eq!(drawn(&legend, 0, 0b01), Some("variable.other"));
    assert_eq!(drawn(&legend, 1, 0b10), None);
    assert_eq!(drawn(&legend, 0, 0b11), None, "the server's rule naming more modifiers");
}

#[test]
fn a_modifier_named_twice_counts_once() {
    let rules = rules(|rules| {
        rules.draw("keyword.a.a", "keyword.control").draw("keyword.b", "keyword.operator")
    });
    let legend = legend(&rules, &["keyword"], &["a", "b"]);

    assert_eq!(drawn(&legend, 0, 0b11), Some("keyword.operator"), "the last added");
}

#[test]
fn a_modifier_past_the_first_thirty_two_is_never_matched() {
    let rules = rules(|rules| rules.draw("function.last", "function.builtin"));
    let mut modifiers: Vec<String> = (0..32).map(|bit| format!("m{bit}")).collect();
    modifiers.push("last".to_string());
    let modifiers: Vec<&str> = modifiers.iter().map(String::as_str).collect();
    let legend = legend(&rules, &["function"], &modifiers);

    assert_eq!(drawn(&legend, 0, u32::MAX), Some("function"));
}

#[test]
fn a_rule_on_a_modifier_the_server_never_sends_does_not_apply() {
    let rules = rules(|rules| rules.draw("function.unsafe", "keyword"));
    let legend = legend(&rules, &["function"], &[]);

    assert_eq!(drawn(&legend, 0, 0), Some("function"));
}

#[test]
fn a_later_rule_for_a_selector_replaces_the_earlier() {
    let rules = rules(|rules| rules.draw("keyword.a.b", "keyword").leave("keyword.b.a.b"));
    let legend = legend(&rules, &["keyword"], &["a", "b"]);
    assert_eq!(drawn(&legend, 0, 0b11), None);

    let mut again = TokenRules::default();
    again.leave("variable").draw("variable", "variable.other");
    assert_eq!(again, *TokenRules::default().draw("variable", "variable.other"));
}

#[test]
fn the_first_selector_that_does_not_read_is_kept_to_report() {
    let rules = rules(|rules| rules.draw("a.b", "type").leave("builtinType.").leave(".x"));
    assert_eq!(rules.unreadable(), Some("builtinType."));
}

#[test]
fn the_client_says_it_understands_every_type_and_modifier_a_rule_names() {
    let names = rules(|rules| rules.draw("keyword.controlFlow", "keyword.control")).names();

    assert!(names.types.contains(&"enumMember".to_string()));
    assert_eq!(names.types.iter().filter(|name| *name == "keyword").count(), 1);
    assert_eq!(names.modifiers, ["readonly", "controlFlow"]);
}
