; Functions

((function_definition
  ("fn"
   (block_expression) @function.inside))
 @function.around)

((function_definition
  (external_source (_) @function.inside)
  .)
 @function.around)

(trait_method_declaration) @function.around

((impl_definition
  ("impl"
   (block_expression) @function.inside))
 @function.around)

(anonymous_lambda_expression
  (block_expression) @function.inside) @function.around

; Tests

((test_definition
  ("test"
   (block_expression) @test.inside))
 @test.around)

; Classes (type-like definitions)

(struct_definition) @class.around
(enum_definition) @class.around
(trait_definition) @class.around
(type_definition) @class.around

; Parameters

((parameters
  (parameter) @parameter.inside @parameter.around
  .
  ","? @parameter.around))

((trait_method_declaration
  (trait_method_parameter) @parameter.inside @parameter.around
  .
  ","? @parameter.around))

((apply_expression
  (arguments
   (argument) @parameter.inside @parameter.around
   .
   ","? @parameter.around)))

((dot_apply_expression
  (argument) @parameter.inside @parameter.around
  .
  ","? @parameter.around))

((dot_dot_apply_expression
  (argument) @parameter.inside @parameter.around
  .
  ","? @parameter.around))

((array_expression
  (_) @parameter.inside @parameter.around
  .
  ","? @parameter.around))

; Comments

(comment) @comment.around
(block_comment) @comment.around
