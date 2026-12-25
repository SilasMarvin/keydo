use std::sync::LazyLock;

use super::ObjectPart::Around;
use super::ObjectPart::Inside;
use super::SyntaxObject::*;
use super::*;
use crate::buffer::core::Buffer;
use crate::catalog::Entry;
use crate::selection;
use crate::selection::Selection;
use crate::syntax::config::LanguageConfig;
use crate::test::plain;
use crate::test::print;
use crate::test::skip_without_grammar;

static LANGUAGES: LazyLock<LanguageRegistry> = LazyLock::new(|| {
    LanguageRegistry::new(LanguageConfig::bundled()).expect("the bundled languages load")
});

/// A buffer in `language`, or `None` when its grammar isn't built.
fn buffer(language: &str, text: &str) -> Option<Buffer> {
    let id = LANGUAGES.language_for_name(language).expect("a built-in language");
    let builder = Buffer::builder().from_rope("objects", text.into()).with_language(id);
    let buffer = builder.with_languages(&LANGUAGES).build().expect("a buffer");
    if buffer.syntax().is_none() {
        skip_without_grammar(language);
        return None;
    }
    Some(buffer)
}

/// `selection` with each range over the `part` of the `object` it is in, or `None` when no language
/// marks that.
fn select(
    buffer: &Buffer,
    selection: Selection,
    object: SyntaxObject,
    part: ObjectPart,
) -> Option<Selection> {
    let text = buffer.rope().slice(..);
    let mut search = ObjectSearch::new(text, buffer.syntax()?, &LANGUAGES, object, part);
    let selected = selection.transform(|range| match search.around(range.cursor(text)) {
        Some(at) => selection::Range::new(at.start, at.end).with_direction(range.direction()),
        None => range,
    });
    search.is_marked().then_some(selected)
}

#[track_caller]
fn selects(language: &str, object: SyntaxObject, part: ObjectPart, before: &str, after: &str) {
    let (text, selection) = print(before);
    let Some(buffer) = buffer(language, &text) else { return };
    let selected = select(&buffer, selection, object, part).expect("the language marks it");
    assert_eq!(plain(buffer.rope().clone(), &selected), after, "{before}");
}

#[track_caller]
fn goes(
    language: &str,
    object: SyntaxObject,
    direction: Direction,
    count: usize,
    before: &str,
    after: &str,
) {
    let (text, selection) = print(before);
    let Some(buffer) = buffer(language, &text) else { return };
    let text = buffer.rope().slice(..);
    let syntax = buffer.syntax().expect("a tree");
    let mut search = ObjectSearch::new(text, syntax, &LANGUAGES, object, ObjectPart::Movement);
    let went = selection.transform(|range| {
        (0..count).fold(range, |range, _| match search.beside(range.cursor(text), direction) {
            Some(at) => selection::Range::new(at.start, at.end).with_direction(direction),
            None => range,
        })
    });
    assert_eq!(plain(buffer.rope().clone(), &went), after, "{before}");
}

#[test]
fn a_function_is_selected_with_and_without_its_signature() {
    let before = "fn a() {}\n\nfn b() { #[x|]#; }\n";
    selects("rust", Function, Inside, before, "fn a() {}\n\nfn b() #[{ x; }|]#\n");
    selects("rust", Function, Around, before, "fn a() {}\n\n#[fn b() { x; }|]#\n");
}

/// The text of the `object` around the first `at` in Rust `code`, which may hold attributes, as
/// marked text may not. `None` when the grammar isn't built.
fn around(object: SyntaxObject, code: &str, at: &str) -> Option<Option<String>> {
    let buffer = buffer("rust", code)?;
    let syntax = buffer.syntax().expect("a tree");
    let text = buffer.rope().slice(..);
    let mut search = ObjectSearch::new(text, syntax, &LANGUAGES, object, ObjectPart::Around);
    let found = search.around(code.find(at).expect("in the code"));
    Some(found.map(|found| code[found].to_owned()))
}

#[test]
fn a_function_comes_with_all_its_attributes() {
    let code = "#[inline]\n#[must_use]\nfn a() -> u8 { 1 }";
    for at in ["1", "inline", "must_use"] {
        let Some(found) = around(Function, code, at) else { return };
        assert_eq!(found.as_deref(), Some(code), "{at}");
    }
}

#[test]
fn the_smallest_object_around_the_cursor_is_selected() {
    let before = "fn a() { b(|x| { #[x|]# }); }";
    selects("rust", Function, Around, before, "fn a() { b(#[|x| { x }|]#); }");
}

#[test]
fn every_selection_gets_its_own_object_and_keeps_its_direction() {
    let before = "fn a() { #(|x)# }\nfn b() { #[y|]# }\nstatic C: u8 = #(1|)#;";
    let after = "#(|fn a() { x })#\n#[fn b() { y }|]#\nstatic C: u8 = #(1|)#;";
    selects("rust", Function, Around, before, after);
}

#[test]
fn an_object_that_ends_the_text_is_selected() {
    selects("rust", Type, Around, "enum A { #[B|]# }", "#[enum A { B }|]#");
}

#[test]
fn characters_of_several_bytes_do_not_shift_the_selection() {
    let before = "/* 字é */ fn a() { \"字\"; #[b|]# }\n";
    selects("rust", Function, Around, before, "/* 字é */ #[fn a() { \"字\"; b }|]#\n");
}

#[test]
fn a_parameter_is_selected_with_its_comma() {
    let before = "fn a(b: #[u8|]#, c: u8) {}";
    selects("rust", Parameter, Inside, before, "fn a(#[b: u8|]#, c: u8) {}");
    selects("rust", Parameter, Around, before, "fn a(#[b: u8,|]# c: u8) {}");
    selects("rust", Parameter, Around, "a(b, #[c|]#)", "a(b, #[c|]#)");
}

#[test]
fn a_run_of_line_comments_is_one_object_around() {
    let before = "// a\n// #[b|]#\nfn c() {}\n";
    selects("rust", Comment, Inside, before, "// a\n#[// b|]#\nfn c() {}\n");
    selects("rust", Comment, Around, before, "#[// a\n// b|]#\nfn c() {}\n");
}

#[test]
fn tests_and_entries_are_told_from_other_code() {
    let code = "#[test]\n#[should_panic]\nfn a() { b }\nfn c() { d }";
    let test = code.split("\nfn c").next();
    assert!(around(Test, code, "b }").is_none_or(|found| found.as_deref() == test));
    assert!(around(Test, code, "d }").is_none_or(|found| found.is_none()));
    selects("rust", Entry, Around, "const A: B = [1, #[2|]#0];", "const A: B = [1, #[20|]#];");
}

#[test]
fn an_elements_children_are_inside_it() {
    let before = "<ul><li>a</li>#[<|]#li>b</li></ul>\n";
    selects("html", Element, Around, before, "<ul><li>a</li>#[<li>b</li>|]#</ul>\n");
    selects("html", Element, Inside, before, "<ul>#[<li>a</li><li>b</li>|]#</ul>\n");
}

#[test]
fn a_language_builds_on_the_objects_it_inherits() {
    selects("tsx", Element, Around, "a = <b>#[c|]#</b>;", "a = #[<b>c</b>|]#;");
    selects("tsx", Type, Around, "interface A { #[b|]#: c }", "#[interface A { b: c }|]#");
    selects("tsx", Function, Inside, "function a() { #[b|]# }", "function a() #[{ b }|]#");
}

#[test]
fn an_embedded_language_is_tried_before_the_one_around_it() {
    let before = "<script>function a() { #[b|]# }</script>\n";
    selects("html", Function, Around, before, "<script>#[function a() { b }|]#</script>\n");
    let after = "<script>#[function a() { b }|]#</script>\n";
    selects("html", Element, Inside, before, after);
    let before = "fn a() { b!(c, #[d|]#); }\n";
    selects("rust", Function, Around, before, "#[fn a() { b!(c, d); }|]#\n");
}

#[test]
fn motions_stop_at_each_object_and_at_the_last() {
    use Direction::*;
    let text = "#[s|]#truct S;\nfn a() {}\nfn b() {}\n";
    goes("rust", Function, Forward, 1, text, "struct S;\n#[fn a() {}|]#\nfn b() {}\n");
    goes("rust", Function, Forward, 2, text, "struct S;\nfn a() {}\n#[fn b() {}|]#\n");
    goes("rust", Function, Forward, 9, text, "struct S;\nfn a() {}\n#[fn b() {}|]#\n");
    goes("rust", Function, Backward, 1, text, text);
    let text = "fn a() {}\nfn b() {}\n#[s|]#truct S;\n";
    goes("rust", Function, Backward, 1, text, "fn a() {}\n#[|fn b() {}]#\nstruct S;\n");
    goes("rust", Function, Backward, 2, text, "#[|fn a() {}]#\nfn b() {}\nstruct S;\n");
}

#[test]
fn motions_reach_objects_with_nothing_between_them() {
    use Direction::*;
    goes("rust", Parameter, Backward, 1, "a(b,#[c|]#)", "a(#[|b,]#c)");
    goes("rust", Parameter, Forward, 1, "a(#[b|]#,c)", "a(b,#[c|]#)");
}

#[test]
fn a_motion_goes_to_the_outermost_of_the_objects_that_start_or_end_together() {
    use Direction::*;
    goes("rust", Entry, Forward, 1, "#[a|]#([[1], 2]);", "a([#[[1]|]#, 2]);");
    goes("rust", Entry, Backward, 1, "a([2, [1]])#[;|]#", "a([2, #[|[1]]#]);");
}

/// Checks every object in `code`, in order.
#[track_caller]
fn marks(language: &str, object: SyntaxObject, part: ObjectPart, code: &str, expected: &[&str]) {
    let Some(buffer) = buffer(language, code) else { return };
    let syntax = buffer.syntax().expect("a tree");
    let text = buffer.rope().slice(..);
    let mut search = ObjectSearch::new(text, syntax, &LANGUAGES, object, part);
    let objects = search.objects_in(syntax.root_layer()).by_start;
    let objects: Vec<_> = objects.into_iter().map(|object| &code[object]).collect();
    assert_eq!(objects, expected, "{language} {object:?} {part:?}");
}

#[test]
fn a_test_is_apart_from_the_function_after_it() {
    let code = "#[test]\nfn a() {}\n#[tokio::test]\nfn b() {}\n#[inline]\nfn c() {}\n";
    let tests = ["#[test]\nfn a() {}", "#[tokio::test]\nfn b() {}"];
    marks("rust", Test, ObjectPart::Around, code, &tests);
    let code = "#[test]\nfn a() {}\nfn b() {}\n#[inline]\nfn c() {}\n";
    marks("sway", Test, ObjectPart::Around, code, &["fn a() {}"]);
    marks("cairo", Test, ObjectPart::Around, code, &["fn a() {}"]);
    let code = "it('a', () => { b; });\nfoo('c', () => { d; });\n";
    marks("typescript", Test, ObjectPart::Inside, code, &["{ b; }"]);
}

#[test]
fn a_definition_comes_with_its_decorators() {
    let code = "@a\n@b\ndef c(): pass\n\n@d\nclass E:\n    def f(): pass\n";
    let functions = ["@a\n@b\ndef c(): pass", "def f(): pass"];
    marks("python", Function, ObjectPart::Around, code, &functions);
    let class = ["@d\nclass E:\n    def f(): pass"];
    marks("python", Type, ObjectPart::Around, code, &class);
}

#[test]
fn definitions_are_marked_in_a_file_that_does_not_parse() {
    let code =
        "def a():\n    pass\n\nclass B:\n    def c(self):\n        pass\n\n    def d(self, x\n";
    let functions = ["def a():\n    pass", "def c(self):\n        pass"];
    marks("python", Function, ObjectPart::Around, code, &functions);
}

#[test]
fn an_interface_can_hold_more_than_methods() {
    for body in ["// a\n\tB()", "io.Reader\n\tB()", "B() // a", "B()\n\tC()\n\t// a"] {
        let code = format!("package a\n\ntype A interface {{\n\t{body}\n}}\n");
        marks("go", Type, ObjectPart::Inside, &code, &[body]);
    }
    marks("go", Type, ObjectPart::Around, "type A interface{}\n", &["type A interface{}"]);
}

#[test]
fn all_the_statements_of_a_lambda_are_inside() {
    let code = "val f = xs.map { x => val a = 1; b(a) }\n";
    marks("scala", Function, ObjectPart::Inside, code, &["val a = 1; b(a)"]);
}

#[test]
fn arguments_are_whole_and_come_with_their_commas() {
    for (language, code, expected) in [
        ("ruby", "def a(b, c = 1)\nend\nd(e, 2)\n", &["b,", "c = 1", "e,", "2"][..]),
        (
            "c-sharp",
            "class A { void B(int c, int d) { E(f, 1); } }",
            &["int c,", "int d", "f,", "1"],
        ),
        ("c-sharp", "class A { int this[int b, int c] => 1; }", &["int b,", "int c"]),
        ("swift", "func a(b: Int, c: Int) { d(1, e: 2) }", &["b: Int,", "c: Int", "1,", "e: 2"]),
        ("javascript", "a = b => b;", &["b"]),
        ("bash", "a b c\n", &["b", "c"]),
    ] {
        marks(language, Parameter, ObjectPart::Around, code, expected);
    }
}

#[test]
fn types_of_every_kind_are_marked() {
    for (language, code, expected) in [
        (
            "typescript",
            "enum A { B }\nabstract class C { }\n",
            &["enum A { B }", "abstract class C { }"][..],
        ),
        ("zig", "const A = union { b: u8, c: u8 };\n", &["const A = union { b: u8, c: u8 };"]),
        ("elixir", "defmodule A do\nend\n", &["defmodule A do\nend"]),
    ] {
        marks(language, Type, ObjectPart::Around, code, expected);
    }
    let code = "const A = struct { b: u8, c: u8 };\n";
    marks("zig", Type, ObjectPart::Inside, code, &["b: u8, c: u8"]);
}

#[test]
fn everything_between_the_first_and_last_child_is_inside() {
    for language in ["html", "xml"] {
        let code = "<a><b>1</b><c>2</c><d>3</d></a>";
        let inside = ["<b>1</b><c>2</c><d>3</d>", "1", "2", "3"];
        marks(language, Element, ObjectPart::Inside, code, &inside);
    }
    marks("tsx", Element, ObjectPart::Inside, "a = <b>1{c}{d}</b>;", &["1{c}{d}"]);
    marks("tsx", Element, ObjectPart::Inside, "a = <b></b>;", &[]);
    marks(
        "elixir",
        Function,
        ObjectPart::Inside,
        "def a do\n  1\n  2\n  3\nend\n",
        &["1\n  2\n  3"],
    );
    let code = "type A interface {\n\tB()\n\tC()\n\tD()\n}\n";
    marks("go", Type, ObjectPart::Inside, code, &["B()\n\tC()\n\tD()"]);
}

#[test]
fn items_of_collections_are_entries() {
    for (language, code, expected) in [
        ("go", "package a\nvar b = []int{1, 2}\n", &["1", "2"][..]),
        ("yaml", "- a\n- b\n", &["- a", "- b"]),
        ("elixir", "[a: 1, b: 2]\n", &["a: 1, b: 2", "a: 1", "b: 2"]),
        ("nix", "[ a b ]", &["a", "b"]),
        ("scss", "a { b: c; }", &["b: c;"]),
    ] {
        marks(language, Entry, ObjectPart::Around, code, expected);
    }
}

#[test]
fn a_line_comment_leaves_out_the_line_ending() {
    for (language, code, comment) in [
        ("rust", "a!(); // b\r\nc!();\r\n", "// b"),
        ("python", "a = 1  # b\r\nc = 2\r\n", "# b"),
        ("rust", "// a\r\n// b\r\nc!();\r\n", "// a\r\n// b"),
    ] {
        marks(language, Comment, ObjectPart::Around, code, &[comment]);
    }
}

#[test]
fn a_tree_of_a_longer_text_has_no_objects() {
    let code = "#[test]\nfn a() { b }\n";
    let Some(buffer) = buffer("rust", code) else { return };
    let syntax = buffer.syntax().expect("a tree");
    let cut = buffer.rope().slice(..12);
    let mut search = ObjectSearch::new(cut, syntax, &LANGUAGES, Test, ObjectPart::Around);
    assert_eq!(search.around(9), None);
}

#[test]
fn an_unknown_predicate_is_an_error() {
    let Some(buffer) = buffer("rust", "") else { return };
    let grammar = buffer.syntax().expect("a tree").tree().root_node().grammar();
    let query = "((line_comment) @comment.inside (#offset! @comment.inside 0 1 0 0))";
    let error = TextObjectQuery::new(grammar, query).unwrap_err().to_string();
    assert!(error.contains("offset!"), "{error}");
}

#[test]
fn a_part_the_language_does_not_mark_is_told_from_one_that_is_not_there() {
    let selected = |object, part| {
        let buffer = buffer("fish", "function a; b; end\n")?;
        Some(select(&buffer, Selection::point(0), object, part))
    };
    let Some(function) = selected(Function, Around) else { return };
    assert_eq!(function.expect("marked").primary().to(), 18);
    assert_eq!(selected(Function, Inside), Some(None));
    assert_eq!(selected(Comment, Around), Some(Some(Selection::point(0))));
}

#[test]
fn a_motion_stops_at_the_movement_capture_over_the_others() {
    let Some(buffer) = buffer("rust", "") else { return };
    let grammar = buffer.syntax().expect("a tree").tree().root_node().grammar();
    let query = "(function_item name: (_) @function.movement body: (_) @function.inside)";
    let query = TextObjectQuery::new(grammar, query).expect("it compiles");
    let capture = |part| query.capture(Function, part).map(|found| found.name(&query.query));
    assert_eq!(capture(ObjectPart::Movement), Some("function.movement"));
    assert_eq!(capture(ObjectPart::Around), None);
}

#[test]
fn cursors_that_go_to_one_object_become_one() {
    use Direction::*;
    let before = "#[s|]#truct S#(;|)#\nfn a() {}\n#(s|)#truct T;\n";
    let after = "struct S;\n#[fn a() {}|]#\n#(s|)#truct T;\n";
    goes("rust", Function, Forward, 1, before, after);
}

#[test]
fn every_bundled_text_object_capture_is_one_keydo_reads() {
    // Read by a predicate, or a string in the pattern.
    const OTHERS: [&str; 4] = ["attr_name", "class_const", "class_method", "test"];
    let capture = regex::Regex::new(r"@([A-Za-z][\w.-]*)").expect("a regex");
    let objects = [Function, Type, Parameter, Comment, Test, Entry, Element];
    for language in LanguageConfig::bundled() {
        let text = language.queries.textobjects.as_str();
        let code: String = text.lines().map(|line| line.split(';').next().unwrap_or("")).collect();
        for name in capture.captures_iter(&code).map(|found| found.extract::<1>().1[0]) {
            let known = objects.iter().any(|object| {
                let part = name.strip_prefix(object.capture());
                [".inside", ".around", ".movement"].map(Some).contains(&part)
            });
            assert!(known || OTHERS.contains(&name), "{}: {name}", language.name);
        }
    }
}

#[test]
fn places_are_chars_however_many_bytes_they_take() {
    let code = "fn 漢() { \"é\" }\nfn b() {}";
    let Some(buffer) = buffer("rust", code) else { return };
    let text = buffer.rope().slice(..);
    let syntax = buffer.syntax().expect("a tree");
    let mut search = ObjectSearch::new(text, syntax, &LANGUAGES, Function, Around);
    assert_eq!(search.around(10), Some(0..14));
    assert_eq!(search.beside(10, Direction::Forward), Some(15..24));
    assert_eq!(search.beside(24, Direction::Backward), Some(15..24));
    assert_eq!(search.beside(15, Direction::Backward), Some(0..14));
    assert_eq!(search.around(24), None, "the end of the text is in none");
    assert_eq!(search.around(25), None);
    assert_eq!(search.beside(25, Direction::Backward), None);
}
