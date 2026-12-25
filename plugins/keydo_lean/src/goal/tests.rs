use serde_json::json;

use super::*;

#[test]
fn goals_are_read_from_the_rendered_markdown_and_the_expected_type_from_the_goal() {
    let goals = json!({ "goals": ["⊢ p"], "rendered": "```lean\n⊢ p\n```" });
    let expected = json!({ "goal": "⊢ Nat", "range": {} });

    assert_eq!(Question::of(GOALS), Some(Question::Goals));
    assert_eq!(Question::of("someone.else"), None);
    assert_eq!(Question::Goals.answer(&goals), Outcome::Said("```lean\n⊢ p\n```".into()));
    assert_eq!(Question::Expected.answer(&expected), Outcome::Said("⊢ Nat".into()));
    assert_eq!(Question::Goals.answer(&Value::Null), Outcome::Nothing, "outside a tactic");
}

#[test]
fn the_panel_shows_what_it_was_told_and_says_so_when_there_is_nothing() {
    let mut panel = GoalPanel::default();

    panel.show(Question::Goals, Outcome::Said("```lean\n⊢ p\n```".into()));
    panel.show(Question::Expected, Outcome::Said("⊢ Nat".into()));
    assert_eq!(
        panel.markdown,
        "**Goals**\n\n```lean\n⊢ p\n```\n\n**Expected type**\n\n```lean\n⊢ Nat\n```"
    );

    panel.show(Question::Goals, Outcome::Nothing);
    panel.show(Question::Expected, Outcome::Nothing);
    assert_eq!(panel.markdown, "", "drawn as one dim line");
}

#[test]
fn one_questions_answer_keeps_the_others_failure() {
    let mut panel = GoalPanel::default();

    panel.show(Question::Goals, Outcome::Failed("lean refused".into()));
    panel.show(Question::Expected, Outcome::Said("Nat".into()));
    assert_eq!(
        panel.markdown,
        "*No goals: lean refused*\n\n**Expected type**\n\n```lean\nNat\n```"
    );

    panel.fail("lean stopped".into());
    assert_eq!(panel.markdown, "*No goals: lean stopped*", "said once for both");
}
