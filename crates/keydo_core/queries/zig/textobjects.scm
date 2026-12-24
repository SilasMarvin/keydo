(function_declaration
  body: (_) @function.inside) @function.around

(test_declaration (block) @test.inside) @test.around

(variable_declaration (identifier) (struct_declaration
  "{" . (_) @class.inside (_)? @class.inside . "}")) @class.around

(variable_declaration (identifier) (enum_declaration
  "{" . (_) @class.inside (_)? @class.inside . "}")) @class.around

(variable_declaration (identifier) (union_declaration
  "{" . (_) @class.inside (_)? @class.inside . "}")) @class.around

(parameters
  ((_) @parameter.inside . ","? @parameter.around) @parameter.around)

(arguments
  ((_) @parameter.inside . ","? @parameter.around) @parameter.around)

(comment) @comment.inside
(comment)+ @comment.around

(initializer_list
  (_) @entry.around)
