; Lean is laid out by indentation, and the grammar nests what follows a line into the node that
; line opens, so the lines after a declaration, block or alternative's first line are one level in.
[
  (def)
  (theorem)
  (example)
  (abbrev)
  (instance)
  (axiom)
  (opaque)
  (structure)
  (inductive)
  (by)
  (do_block)
  (fun)
  (match_alt)
  (ctor_alt)
  (tactic_case)
  (if_then_else)
  (paren)
  (list_lit)
  (array_lit)
  (anon_ctor)
  (struct_lit)
  (set_builder)
] @indent

; The scanner stands an empty identifier in for a term not typed yet, like the body after
; `:= by`, so a new line after it continues the node it is missing from.
((identifier) @extend
  (#eq? @extend ""))

; `where` ending a line opens the fields or definitions below it, even before there are any.
"where" @extend
(ERROR
  "where" @extend) @indent

; A new line after the last field or constructor, indented past the first line, adds another.
[
  (structure)
  (inductive)
  (where_decls)
] @extend

; A focusing bullet's tactic, with the lines continuing it.
((app) @indent
  (#match? @indent "^(·|\\.)\\s"))

[
  ")"
  "]"
  "}"
  "⟩"
] @outdent

; `else`, `where` and `deriving` line up with what they continue.
(if_then_else "else" @outdent)
; An `else if` continues the chain rather than nesting in it.
(if_then_else "else" (if_then_else) @outdent)
; A proof after a signature that runs over several lines is one level in, not two.
(def (by) @outdent)
(theorem (by) @outdent)
(example (by) @outdent)
(instance (by) @outdent)
(where_decls "where" @outdent)
(structure "deriving" @outdent)

[
  (str_lit)
  (interpolated_str)
  (block_comment)
  (doc_comment)
  (module_doc_comment)
] @opaque
