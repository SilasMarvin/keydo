//! The keys to compare with Neovim's.

use std::fmt;

use rand::Rng;
use rand::SeedableRng;
use rand::rngs::StdRng;
use rand::seq::IndexedRandom;
use serde::Deserialize;
use serde::Serialize;

/// Keys to press on a text. Each step is a whole command, after which the two are compared.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Case {
    pub(super) text: String,
    pub(super) line: usize,
    pub(super) column: usize,
    /// Written as in a binding.
    pub(super) keys: Vec<String>,
}

impl fmt::Display for Case {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { text, line, column, keys } = self;
        write!(f, "{text:?} at {line}:{column}, {}", keys.join(" | "))
    }
}

#[derive(Serialize)]
pub(super) struct NeovimCase {
    text: String,
    line: usize,
    column: usize,
    keys: Vec<String>,
}

impl Case {
    pub(super) fn for_neovim(&self) -> NeovimCase {
        let key = |key: &str| match key {
            "<" => "<lt>".to_owned(),
            _ if key.chars().count() == 1 => key.to_owned(),
            "Backspace" => "<BS>".to_owned(),
            "Delete" => "<Del>".to_owned(),
            _ => format!("<{}>", key.replace("Ctrl+", "C-")),
        };
        let keys = |keys: &String| keys.split(' ').map(key).collect();
        NeovimCase {
            text: self.text.clone(),
            line: self.line,
            column: self.column,
            keys: self.keys.iter().map(keys).collect(),
        }
    }
}

const TEXTS: [&str; 7] = [
    "foo.bar  baz_1 (qux)\n    indented line\n\nlast one\n",
    "a\n\n\n    b c\n   \nend.\n",
    "call(one, [two, {three}], \"a \\\" b\") + 'x'\n",
    "fn main() {\n    let x = 10;\n    if x {\n        y(-7);\n    }\n}\n",
    "one two three four five six\none two three four five six\nseven\n",
    "caf\u{e9} na\u{ef}ve \u{fc}ber\n\u{e9}t\u{e9}\n",
    "no newline at end",
];

const MOTIONS: [&str; 46] = [
    "h", "l", "j", "k", "w", "b", "e", "W", "B", "E", "g e", "g E", "0", "^", "$", "g _", "|",
    "Enter", "-", "_", "G", "g g", "%", "}", "{", "f o", "F o", "t o", "T e", "f e", "2 w", "3 e",
    "2 b", "3 l", "2 j", "2 k", "3 G", "2 $", "5 |", "2 f e", "2 }", "2 t e", "3 W", "2 g e",
    "2 _", "2 Enter",
];

/// Motions that search. Each makes the search `n` and `N` repeat.
const SEARCHES: [&str; 10] = [
    "*",
    "#",
    "g *",
    "g #",
    "2 *",
    "/ o Enter",
    "? e Enter",
    "2 / e Enter",
    "/ n e Enter",
    "/ q q q Enter",
];

const OBJECTS: [&str; 20] = [
    "i w", "a w", "i W", "a W", "i p", "a p", "i (", "a (", "i [", "a ]", "i {", "a }", "i \"",
    "a \"", "i '", "a '", "2 i w", "2 a w", "2 i (", "i b",
];

const OPERATORS: [&str; 10] = ["d", "c", "y", ">", "<", "g u", "g U", "g ~", "2 d", "\" a d"];

/// Whole commands that take no motion.
const COMMANDS: [&str; 44] = [
    "x",
    "3 x",
    "X",
    "2 X",
    "D",
    "2 D",
    "Y",
    "d d",
    "2 d d",
    "y y",
    "3 y y",
    "> >",
    "< <",
    "2 > >",
    "g u u",
    "g U U",
    "g ~ ~",
    "p",
    "P",
    "2 p",
    "J",
    "3 J",
    "g J",
    "~",
    "4 ~",
    "r z",
    "3 r z",
    "Ctrl+a",
    "5 Ctrl+a",
    "Ctrl+x",
    "i X Esc",
    "a X Y Esc",
    "I X Esc",
    "A X Esc",
    "o X Esc",
    "O X Esc",
    "s X Esc",
    "S X Esc",
    "C X Esc",
    "c c X Esc",
    "o Esc",
    "3 i X Y Esc",
    "2 o X Esc",
    "2 A X Esc",
];

const VISUAL_ENDS: [&str; 22] = [
    "d", "y", "c X Esc", "> ", "<", "u", "U", "~", "r z", "J", "p", "x", "s X Esc", "g J", "Esc",
    "o d", "D", "X", "Y", "C X Esc", "S X Esc", "R X Esc",
];

/// How a block selection can end, besides those.
const BLOCK_ENDS: [&str; 9] =
    ["I X Esc", "A X Esc", "$ A X Esc", "$ d", "$ y", "O d", "O I X Esc", "I Esc", "c Esc"];

/// Commands that build on each other, each played on every text.
const SEQUENCES: [&[&str]; 144] = [
    &["\" a y w", "w", "\" A y w", "\" a p"],
    &["\" a y y", "\" b y w", "\" a P", "\" b p"],
    &["d d", "d d", "\" 2 p", "\" 1 P"],
    &["y w", "d w", "\" 0 P", "\" - p"],
    &["\" _ d w", "p"],
    &["x p"],
    &["c w X Esc", "w"],
    &["A Space b Backspace c Esc", "j"],
    &["a b Backspace Backspace X Esc"],
    &["i a Enter b Esc"],
    &["i a Left b Esc"],
    &["i a b Left Left Right c Esc", "u g g 0"],
    &["A X Home Y End Z Esc"],
    &["i a Up b Down c Esc"],
    &["o a Enter b Esc", "u g g 0"],
    &["O a Esc"],
    &["y w", "i Ctrl+r \" Esc"],
    &["v l l Esc", "0", "g v d"],
    &["V j Esc", "g g", "g v y", "P"],
    &["v e o h y"],
    &["v e V d"],
    &["V v d"],
    &["v 2 l U", "w"],
    &["V >", "j"],
    &["v i w i w y"],
    &["v i ( i ( d"],
    &["v a ( a ( d"],
    &["v i \" i \" y"],
    &["V i p i p y"],
    &["v i p a p y"],
    &["3 x", "2 u g g 0", "Ctrl+r g g 0"],
    &["x", "x", "i X Y Esc", "3 u g g 0", "2 Ctrl+r g g 0"],
    &["f e", ";", "2 ;", ",", "d ;"],
    &["/ e Enter", "n", "N", "2 n", "2 N"],
    &["? e Enter", "n", "N", "2 n", "2 N"],
    &["*", "n", "N", "N"],
    &["#", "n", "N", "N"],
    &["/ e Enter", "d n", "d N"],
    &["d / e Enter", "p"],
    &["c / e Enter X Esc"],
    &["y ? e Enter", "P"],
    &["/ e Enter", "v n y", "V N d"],
    &["v / e Enter d", "u g g 0"],
    &["v l *", "n"],
    &["v l #", "n"],
    &["/ e Enter", "/ Enter", "? Enter", "n"],
    &["Ctrl+v j l d", "p", "P"],
    &["Ctrl+v j l y", "$ p", "0 P", "2 p"],
    &["Ctrl+v j j y", "G p", "u g g 0"],
    &["Ctrl+v j I X Y Esc", "u g g 0", "Ctrl+r g g 0"],
    &["Ctrl+v j l A X Esc"],
    &["Ctrl+v j $ A X Esc"],
    &["Ctrl+v j l c X Y Esc", "j", "u g g 0"],
    &["Ctrl+v j l Esc", "g g 0", "g v d"],
    &["y w", "Ctrl+v j l p", "P"],
    &["d f Esc", "x", "d i Esc", "x"],
    &["2 d t Esc", "\" a r Esc", "x"],
    &["G o Ctrl+u Esc", "G o X Ctrl+w Y Esc"],
    &["d g j", "d g k"],
    &["v l l Esc", "0 i X X Esc", "g v y"],
    &["V >", "g v y"],
    // Counts.
    &["2 d w", "3 .", "."],
    &["x", "3 .", ".", "2 ."],
    &["2 d 2 l", "."],
    &["d d", ".", "p", "."],
    &["3 i a b Esc", ".", "2 ."],
    &["2 A X Enter Y Esc", "g g ."],
    &["2 o X Esc", "."],
    &["2 O X Esc", "."],
    &["3 o Esc", "."],
    &["2 a X Left Y Esc", "."],
    &["3 A X End Esc", "."],
    &["3 A X Home Esc", "."],
    &["3 A X Right Esc", "."],
    &["c 2 w X Esc", "w .", "2 ."],
    &["2 s X Esc", "l ."],
    // What counts as a change.
    &["x", "d f Q", "."],
    &["x", "d Esc", "."],
    &["x", "r Esc", "."],
    &["x", "c i ( X Esc", "g g ."],
    &["x", "y w", "."],
    &["x", "u g g 0", "."],
    &["x", "w", ". ."],
    &["A X Esc", "i Esc", "."],
    &["D", "x", "x", "0 ."],
    &["x", "0 X", "l l ."],
    &["x", "0 d h", "l l ."],
    &["x", "G J", "g g ."],
    &["x", "$ 5 r z", "0 ."],
    &["x", "Ctrl+a", "."],
    &["x", "\" b p", "."],
    &["x", "G d j", "g g ."],
    &["x", "g g d k", "."],
    &["."],
    // Each kind of change.
    &["r z", "w ."],
    &["~", "."],
    &["2 ~", "."],
    &["J", "."],
    &["Ctrl+a", ".", "3 .", "."],
    &["> >", "j ."],
    &["g U w", "w ."],
    &["d i w", "w ."],
    &["d a w", "."],
    &["d t e", "."],
    &["C X Esc", "j 0 ."],
    &["c c X Esc", "j ."],
    &["\" a d w", "\" b .", "\" a P"],
    &["d w", "\" a .", ".", "\" a P"],
    &["v l d", "\" a .", "\" a P"],
    &["\" 1 p", "\" a .", "."],
    &["d d", "d d", "\" 1 p", ".", "."],
    // Typing.
    &["c w X Y Esc", "w .", "w ."],
    &["A Space X Ctrl+w Y Esc", "g g ."],
    &["A Ctrl+w X Esc", "g g ."],
    &["A Backspace Backspace X Esc", "g g ."],
    &["g g 0 i X Y Ctrl+u Z Esc", "w ."],
    &["g g 0 o X Enter Y Z Ctrl+w W Esc", "."],
    &["g g 0 c w X Home Ctrl+u Esc", "w ."],
    &["g g 0 c w X Home Ctrl+w Esc", "w ."],
    &["i X Enter Y Esc", "j ."],
    &["i X Delete Y Esc", "w ."],
    &["o X Enter Y Esc", "."],
    &["c w X Y Left Esc", "w ."],
    &["c w X Y Left Z Esc", "w ."],
    &["y w", "i Ctrl+r \" Esc", "x", "P", "."],
    // Searches.
    &["d / e Enter", "."],
    &["d / e Enter", "/ o Enter", "."],
    &["/ e Enter", "d n", "/ o Enter", "."],
    &["d *", "w", "."],
    &["d #", "w", "."],
    &["d g *", "j", "."],
    &["c * X Esc", "w", "."],
    &["f e", "d ;", "f o", "0", "."],
    &["f e", "d ,", "f o", "$", "."],
    &["t e", "d ;", "0", "."],
    // Selections.
    &["v l l d", ".", "4 ."],
    &["v j d", "."],
    &["V j d", ".", "3 ."],
    &["v l c X Esc", "w ."],
    &["Ctrl+v j l d", "$ ."],
    &["Ctrl+v j l A X Esc", "$ ."],
    &["Ctrl+v j l A X Esc", "$ h ."],
    &["v e g U", "w ."],
    &["V >", "j ."],
];

/// The keys of `operator` over `target`, leaving insert mode if it goes there.
fn operated(operator: &str, target: &str) -> String {
    let typed = if operator.ends_with('c') { " X Esc" } else { "" };
    format!("{operator} {target}{typed}")
}

fn case(text: &str, line: usize, column: usize, keys: &[&str]) -> Case {
    let keys = keys.iter().map(|keys| keys.trim().to_owned()).collect();
    Case { text: text.to_owned(), line, column, keys }
}

/// Every column of every line of `text` that normal mode can be at.
fn places(text: &str) -> Vec<(usize, usize)> {
    let lines = text.strip_suffix('\n').unwrap_or(text).split('\n').enumerate();
    lines
        .flat_map(|(line, content)| {
            (0..content.chars().count().max(1)).map(move |column| (line, column))
        })
        .collect()
}

/// A number for `keys`, so that each command starts at a different place in a text, and at the same
/// one whatever is added beside it.
fn spread(keys: &str) -> usize {
    keys.bytes().fold(7, |sum: usize, byte| sum.wrapping_mul(31).wrapping_add(byte.into()))
}

/// Each command alone from a few places in each text, and sequences of them.
pub(super) fn listed() -> Vec<Case> {
    let mut cases = Vec::new();
    let mut add = |keys: &str| {
        for (index, text) in TEXTS.iter().enumerate() {
            let places = places(text);
            let (line, column) = places[(spread(keys) + index * 3) % places.len()];
            cases.push(case(text, line, column, &[keys]));
        }
    };
    MOTIONS.iter().chain(&COMMANDS).for_each(|keys| add(keys));
    SEARCHES.iter().for_each(|keys| add(keys));
    for motion in MOTIONS.iter().step_by(3).chain(&["j", "2 j l", "j 2 l", "k h", "j w", "j $"]) {
        for end in VISUAL_ENDS.iter().chain(&BLOCK_ENDS) {
            add(&format!("Ctrl+v {motion} {}", end.trim()));
        }
    }
    for operator in ["d", "c", "y", ">", "g U"] {
        for target in MOTIONS.iter().chain(&OBJECTS).chain(&SEARCHES) {
            add(&operated(operator, target));
        }
    }
    for keys in SEQUENCES {
        for text in TEXTS {
            let places = places(text);
            let (line, column) = places[spread(&keys.concat()) % places.len()];
            cases.push(case(text, line, column, keys));
        }
    }
    // A selection ends where its last character does, which can be wide.
    for keys in [["v l d", "j 0", "."], ["v l c X Esc", "j 0", "."], ["v j d", "j 0", "."]] {
        cases.push(case("世界 one\n世 two\nabcdefgh\nabcdefgh\nabcdefgh\n", 0, 0, &keys));
    }
    cases
}

/// Sequences of commands made up from `seed`.
pub(super) fn generated(seed: u64, count: usize) -> Vec<Case> {
    let mut rng = StdRng::seed_from_u64(seed);
    (0..count).map(|_| made_up(&mut rng)).collect()
}

fn made_up(rng: &mut StdRng) -> Case {
    let text = TEXTS.choose(rng).expect("texts");
    let (line, column) = *places(text).choose(rng).expect("places");
    let mut keys: Vec<String> = Vec::new();
    let (mut found, mut changed, mut searched) = (false, false, false);
    for _ in 0..rng.random_range(1..=4) {
        let motion = *MOTIONS.choose(rng).expect("motions");
        let step = match rng.random_range(0..14) {
            0 | 1 => motion.to_owned(),
            2 | 3 => {
                changed = true;
                (*COMMANDS.choose(rng).expect("commands")).to_owned()
            }
            4 | 5 => {
                let operator = *OPERATORS.choose(rng).expect("operators");
                changed |= operator != "y";
                let target = if rng.random() { OBJECTS.choose(rng) } else { MOTIONS.choose(rng) };
                operated(operator, target.expect("targets"))
            }
            6 | 7 => {
                let mode = if rng.random() { "v" } else { "V" };
                let extend =
                    if rng.random_range(0..4) == 0 { OBJECTS.choose(rng) } else { Some(&motion) };
                let end = *VISUAL_ENDS.choose(rng).expect("ends");
                changed = true;
                format!("{mode} {} {}", extend.expect("extensions"), end.trim())
            }
            10 => (*SEARCHES.choose(rng).expect("searches")).to_owned(),
            11 if searched => (if rng.random() { "n" } else { "N" }).to_owned(),
            12 | 13 => {
                let ends = if rng.random() { &VISUAL_ENDS[..] } else { &BLOCK_ENDS[..] };
                let end = *ends.choose(rng).expect("ends");
                let down = if rng.random() { "j " } else { "" };
                changed = true;
                format!("Ctrl+v {down}{motion} {}", end.trim())
            }
            8 if found => (if rng.random() { ";" } else { "," }).to_owned(),
            9 if changed => (if rng.random() { "." } else { "2 ." }).to_owned(),
            // Undo leaves the cursor in another place than Neovim's, so it is put back.
            _ if changed => "u g g 0".to_owned(),
            _ => motion.to_owned(),
        };
        searched |= SEARCHES.contains(&step.as_str());
        found |= ["f ", "t ", "F ", "T "].iter().any(|find| step.contains(find));
        keys.push(step);
    }
    Case { text: (*text).to_owned(), line, column, keys }
}
