; Ported from tree-sitter-lean's own queries to Helix capture names; later patterns win.

(identifier) @variable

; Comments

(line_comment) @comment.line
(block_comment) @comment.block
(doc_comment) @comment.block.documentation
(module_doc_comment) @comment.block.documentation

; Literals

(num_lit) @constant.numeric.integer
(scientific_lit) @constant.numeric.float
(char_lit) @constant.character
(str_lit) @string
(interpolated_str) @string
(raw_string) @string.special
(escape_sequence) @constant.character.escape
(name_lit) @string.special.symbol

[
  (true_const)
  (false_const)
] @constant.builtin.boolean

[
  (type_const)
  (sort_const)
  (prop_const)
] @type.builtin

[
  (sorry)
  "admit"
] @keyword.control.exception

; Holes and metavariables

[
  (hole)
  (synth_hole)
] @variable.builtin
(named_hole (identifier) @variable.builtin)

; Calls

(app fn: (identifier) @function)

((identifier) @type
 (#match? @type "(^|\\.)[A-Z][^.]*$"))

; The grammar parses do-notation and tactic blocks as plain applications.
((identifier) @keyword.control
 (#any-of? @keyword.control
  "for" "in" "return" "unless" "break" "continue" "try" "catch" "finally"))

((identifier) @keyword
 (#any-of? @keyword
  "intro" "intros" "rintro" "exact" "apply" "refine" "refine'" "use" "constructor"
  "rcases" "rw" "rewrite" "rwa" "erw" "simp" "simp_all" "simpa" "dsimp" "unfold" "split"
  "omega" "decide" "contradiction" "assumption" "trivial" "exfalso" "subst" "specialize"
  "norm_num" "linarith" "nlinarith" "positivity" "ring" "ring_nf" "aesop" "grind" "calc"
  "first" "repeat" "all_goals" "any_goals" "focus" "next" "congr" "ext" "funext" "symm"
  "exact?" "apply?"))

; Declarations

(def name: (identifier) @function)
(theorem name: (identifier) @function)
(abbrev name: (identifier) @function)
(opaque name: (identifier) @function)
(constant name: (identifier) @function)
(axiom name: (identifier) @function)
(instance name: (identifier) @function)

(structure name: (identifier) @type)
(inductive name: (identifier) @type)

(ctor name: (identifier) @constructor)
(ctor_alt name: (identifier) @constructor)

(field name: (identifier) @variable.other.member)
(proj field: (identifier) @variable.other.member)
(proj field: (num_lit) @constant.numeric.integer)

(paren arg_name: (identifier) @variable.parameter)

(explicit_binder name: (identifier) @variable.parameter)
(implicit_binder name: (identifier) @variable.parameter)
(strict_implicit_binder name: (identifier) @variable.parameter)
(instance_binder name: (identifier) @variable.parameter)

(universe name: (identifier) @type.parameter)

; Modules and namespaces

(namespace name: (identifier) @namespace)
(section name: (identifier) @namespace)
(end name: (identifier) @namespace)

(import name: (identifier) @namespace)
(open namespace: (identifier) @namespace)
(open scoped: (identifier) @namespace)
(open only: (identifier) @function)
(export namespace: (identifier) @namespace)
(export only: (identifier) @function)

(attributes name: (identifier) @attribute)

; Keywords

[
  (moduleTk)
  (prelude)
  (public)
  (meta)
  (all)
  (public_section)
  "import"
] @keyword.control.import

[
  "def"
  "theorem"
  "lemma"
  "example"
  "abbrev"
  "instance"
  "axiom"
  "opaque"
  "constant"
] @keyword.function

[
  "structure"
  "inductive"
  "class"
  "extends"
  "deriving"
] @keyword.storage.type

[
  "namespace"
  "section"
  "end"
  "variable"
  "universe"
  "universes"
  "open"
  "export"
  "where"
  "attribute"
  "set_option"
  "in"
  "initialize"
  "builtin_initialize"
] @keyword

[
  "syntax"
  "macro"
  "macro_rules"
  "elab_rules"
  "declare_syntax_cat"
  "notation"
  "infix"
  "infixl"
  "infixr"
  "prefix"
  "postfix"
] @keyword

[
  "noncomputable"
  "partial"
  "nonrec"
  "private"
  "protected"
  "unsafe"
  "mut"
  "scoped"
  "local"
] @keyword.storage.modifier

[
  "#check"
  "#check_failure"
  "#eval"
  "#exit"
  "#print"
  "#print_axioms"
  "#reduce"
  "#synth"
  "#version"
] @keyword.directive

[
  "fun"
  "λ"
] @keyword.function

[
  "let"
  "letI"
  "have"
  "haveI"
  "show"
  "from"
  "suffices"
  "obtain"
  "by"
  "do"
  "using"
  "generalizing"
  "case"
  "cases"
  "induction"
  "by_cases"
] @keyword

[
  "if"
  "then"
  "else"
  "match"
  "with"
] @keyword.control.conditional

"for" @keyword.control.repeat

[
  "forall"
  "∀"
  "exists"
  "∃"
  "Π"
  "Σ"
] @keyword.operator

; Operators

[
  "→" "->" "↔" "<->" "↦" "=>"
  "∨" "||" "∧" "&&" "¬" "!"
  "=" "==" "≠" "!=" "<" "≤" "<=" ">" "≥" ">="
  "∈" "∉" "⊆" "⊂" "⊇" "⊃"
  "≡" "≢" "~" "≃" "≅"
  "::" "++"
  "+" "-" "*" "/" "%"
  "∪" "∩" "\\"
  "^" "∘" "▸"
  "|>" "<|"
  ">>" "<<" ">>>" "<<<"
  ">>=" "=<<"
  "<$>" "<*>" "<|>" "<&>" "<;>"
  "&&&" "|||" "^^^"
  "←" "<-"
  ":=" ":"
] @operator

; Punctuation

["," ";" "|"] @punctuation.delimiter
["(" ")" "{" "}" "[" "]" "⟨" "⟩" "⦃" "⦄" "{{" "}}"] @punctuation.bracket
"@[" @attribute
