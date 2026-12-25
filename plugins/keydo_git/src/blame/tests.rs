use super::*;

fn info(author: &str, summary: &str) -> BlameLineInfo {
    BlameLineInfo { author: author.into(), date: "3w".into(), summary: summary.into() }
}

/// The body must always be exactly `BLAME_WIDTH - SEP_W` columns, or the `│` and the
/// gutters to its right would misalign line to line.
#[test]
fn body_is_always_the_reserved_width() {
    let expected = (BLAME_WIDTH - SEP_W) as usize;
    let long = info("A Very Long Contributor Name", "A summary that runs well past the column");
    for body in [
        blame_body(None),
        blame_body(Some(&info("Silas Marvin", "Fix it"))),
        blame_body(Some(&long)),
    ] {
        assert_eq!(body.chars().count(), expected, "body {body:?} must be {expected} cols");
    }
}

#[test]
fn overlong_fields_get_an_ellipsis() {
    let body = blame_body(Some(&info("A Very Long Contributor Name", "short")));
    assert!(body.contains('…'), "a name past {AUTHOR_W} cols should be ellipsized: {body:?}");
}

#[test]
fn short_name_is_not_truncated() {
    // "Silas Marvin" (12) fits within AUTHOR_W (14) — the regression that showed "Silas Ma".
    let body = blame_body(Some(&info("Silas Marvin", "Fix it")));
    assert!(body.contains("Silas Marvin"), "full name should survive: {body:?}");
}
