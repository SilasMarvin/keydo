use super::*;

#[test]
fn parse_key_chord_with_modifiers() {
    let chord = parse_key_chord("Ctrl+Alt+Shift+Tab").expect("chord parses");
    assert_eq!(chord.code, KeyCode::Tab);
    assert!(chord.modifiers.contains(KeyModifiers::CONTROL));
    assert!(chord.modifiers.contains(KeyModifiers::ALT));
    assert!(chord.modifiers.contains(KeyModifiers::SHIFT));
}

#[test]
fn key_chord_display_round_trips_through_parse() {
    for token in ["g", "W", "Ctrl+u", "Ctrl+Alt+Tab", "PageUp", "Space", "F5", "|"] {
        let chord = parse_key_chord(token).expect("chord parses");
        assert_eq!(chord.to_string(), token);
        assert_eq!(parse_key_chord(&chord.to_string()).unwrap(), chord);
    }
}

#[test]
fn shift_tab_from_the_terminal_matches_a_shift_tab_binding() {
    // Terminals send BackTab, some with SHIFT set and some without.
    for modifiers in [crossterm::event::KeyModifiers::SHIFT, crossterm::event::KeyModifiers::NONE] {
        let event = crossterm::event::KeyEvent::new(crossterm::event::KeyCode::BackTab, modifiers);
        let pressed = KeyChord::from_crossterm(&event).expect("a press");
        assert_eq!(pressed, parse_key_chord("Shift+Tab").expect("chord parses"));
    }
}

#[test]
fn parse_key_chord_rejects_unknown_modifier() {
    let err = parse_key_chord("Unknown+A").expect_err("reject unknown modifier");
    assert!(matches!(err, ParseKeySequenceError::InvalidChord { .. }));
}

#[test]
fn parse_key_chord_rejects_duplicate_modifier() {
    let err = parse_key_chord("Ctrl+Ctrl+A").expect_err("reject duplicate modifier");
    assert!(matches!(err, ParseKeySequenceError::InvalidChord { .. }));
}

#[test]
fn parse_key_chord_rejects_shift_character() {
    let err = parse_key_chord("Shift+K").expect_err("reject shift character");
    assert!(matches!(err, ParseKeySequenceError::InvalidChord { .. }));
}

#[test]
fn parse_key_chord_allows_extended_modifiers() {
    let chord = parse_key_chord("Ctrl+Super+Hyper+Meta+Tab").expect("chord parses");
    assert_eq!(chord.code, KeyCode::Tab);
    assert!(chord.modifiers.contains(KeyModifiers::CONTROL));
    assert!(chord.modifiers.contains(KeyModifiers::SUPER));
    assert!(chord.modifiers.contains(KeyModifiers::HYPER));
    assert!(chord.modifiers.contains(KeyModifiers::META));
}

#[test]
fn parse_key_sequence_with_leader() {
    let sequence = KeySequence::parse("Leader k").expect("sequence parses");
    assert!(matches!(sequence.0[0], KeySequenceToken::Leader));
    match &sequence.0[1] {
        KeySequenceToken::Chord(chord) => {
            assert_eq!(chord.code, KeyCode::Char('k'));
            assert!(chord.modifiers.is_empty());
        }
        _ => panic!("expected chord token"),
    }
    assert!(sequence.chords_only().is_none());
}

#[test]
fn parse_key_code_special_keys() {
    let cases = [
        ("Enter", KeyCode::Enter),
        ("Esc", KeyCode::Esc),
        ("Tab", KeyCode::Tab),
        ("Backspace", KeyCode::Backspace),
        ("Delete", KeyCode::Delete),
        ("Insert", KeyCode::Insert),
        ("Home", KeyCode::Home),
        ("End", KeyCode::End),
        ("PageUp", KeyCode::PageUp),
        ("PageDown", KeyCode::PageDown),
        ("Left", KeyCode::Left),
        ("Right", KeyCode::Right),
        ("Up", KeyCode::Up),
        ("Down", KeyCode::Down),
        ("Space", KeyCode::Char(' ')),
    ];

    for (input, expected) in cases {
        let code = parse_key_code(input).expect("special key parses");
        assert_eq!(code, expected);
    }
}

#[test]
fn parse_key_code_function_keys() {
    assert_eq!(parse_key_code("F1").unwrap(), KeyCode::F(1));
    assert_eq!(parse_key_code("F24").unwrap(), KeyCode::F(24));
    assert!(matches!(parse_key_code("F0"), Err(ParseKeySequenceError::InvalidFunctionKey { .. })));
    assert!(matches!(parse_key_code("F25"), Err(ParseKeySequenceError::InvalidFunctionKey { .. })));
    assert!(matches!(parse_key_code("f1"), Err(ParseKeySequenceError::InvalidKey { .. })));
    // A bare `F` is the character, not a function key.
    assert_eq!(parse_key_code("F").unwrap(), KeyCode::Char('F'));
    assert!(matches!(parse_key_code("Fx"), Err(ParseKeySequenceError::InvalidKey { .. })));
}

#[test]
fn parse_key_code_rejects_aliases() {
    assert!(matches!(parse_key_code("Escape"), Err(ParseKeySequenceError::InvalidKey { .. })));
    assert!(matches!(parse_key_code("Return"), Err(ParseKeySequenceError::InvalidKey { .. })));
    assert!(matches!(parse_key_code("PgUp"), Err(ParseKeySequenceError::InvalidKey { .. })));
}

#[test]
fn parse_key_code_single_character() {
    assert_eq!(parse_key_code("a").unwrap(), KeyCode::Char('a'));
    assert_eq!(parse_key_code("Z").unwrap(), KeyCode::Char('Z'));
    assert!(matches!(parse_key_code("ab"), Err(ParseKeySequenceError::InvalidKey { .. })));
}
