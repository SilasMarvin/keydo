; Scopes

[
  (def)
  (theorem)
  (example)
  (abbrev)
  (instance)
  (structure)
  (inductive)
  (fun)
  (let)
  (have)
  (forall)
  (exists)
  (match_alt)
  (by)
  (do_block)
] @local.scope

; Definitions

(explicit_binder name: (identifier) @local.definition.variable.parameter)
(implicit_binder name: (identifier) @local.definition.variable.parameter)
(strict_implicit_binder name: (identifier) @local.definition.variable.parameter)
(instance_binder name: (identifier) @local.definition.variable.parameter)

; References

(identifier) @local.reference
