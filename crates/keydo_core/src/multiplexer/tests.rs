use super::*;

fn render(args: &'static [&'static str], script: &str) -> Vec<String> {
    let template = CommandTemplate { program: "mux", args };
    let config = MultiplexerConfig::new(template, template).unwrap();
    config.render_float(&CommandTemplateVars { script }).args
}

#[test]
fn expands_script_sh() {
    let args = render(&["display-popup", "bash -c {script_sh}"], "echo 'hi'");
    assert_eq!(args[1], "bash -c 'echo '\"'\"'hi'\"'\"''");
}

#[test]
fn expands_every_placeholder_in_an_arg() {
    let args = render(&["run", "é{script}ü{script_sh}{script}"], "echo hi");
    assert_eq!(args, vec!["run", "éecho hiü'echo hi'echo hi"]);
}

#[test]
fn keeps_other_braces_literal() {
    let args =
        render(&["do", "${HOME} awk '{print}' {x} { a = 1 } {} {{script}} {script"], "echo hi");
    assert_eq!(args[1], "${HOME} awk '{print}' {x} { a = 1 } {} {echo hi} {script");
}

#[test]
fn does_not_expand_placeholders_inside_the_script() {
    assert_eq!(render(&["{script}"], "echo {script_sh}"), vec!["echo {script_sh}"]);
}

#[test]
fn new_requires_a_script_placeholder() {
    let template = CommandTemplate { program: "mux", args: &["run", "{scritp}"] };
    let err = MultiplexerConfig::new(template, template).unwrap_err();
    assert_eq!(err.to_string(), "Multiplexer float must include {script} or {script_sh}");
}
