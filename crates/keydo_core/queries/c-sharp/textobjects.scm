[
  (class_declaration body: (_) @class.inside)
  (struct_declaration body: (_) @class.inside)
  (interface_declaration body: (_) @class.inside)
  (enum_declaration body: (_) @class.inside)
  (delegate_declaration)
  (record_declaration body: (_)? @class.inside)
] @class.around

(constructor_declaration body: (_) @function.inside) @function.around

(destructor_declaration body: (_) @function.inside) @function.around

(method_declaration body: (_) @function.inside) @function.around

(local_function_statement body: (_) @function.inside) @function.around

(lambda_expression body: (_) @function.inside) @function.around

(property_declaration
  [(accessor_list) (arrow_expression_clause)] @function.inside) @function.around

(parameter_list
  ((parameter) @parameter.inside . ","? @parameter.around) @parameter.around)

(bracketed_parameter_list
  ((parameter) @parameter.inside . ","? @parameter.around) @parameter.around)

(argument_list
  ((argument) @parameter.inside . ","? @parameter.around) @parameter.around)

(comment) @comment.inside

(comment)+ @comment.around

(initializer_expression
  (_) @entry.around)

(enum_member_declaration) @entry.around
