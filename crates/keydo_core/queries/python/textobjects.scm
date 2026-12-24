; A decorated definition is one object with its decorators, so a bare one is matched by its
; parent, which is an ERROR while the file is being typed in.
(module
  (function_definition
    body: (block)? @function.inside) @function.around)

(ERROR
  (function_definition
    body: (block)? @function.inside) @function.around)

(block
  (function_definition
    body: (block)? @function.inside) @function.around)

(decorated_definition
  definition: (function_definition
    body: (block)? @function.inside)) @function.around

(module
  (class_definition
    body: (block)? @class.inside) @class.around)

(ERROR
  (class_definition
    body: (block)? @class.inside) @class.around)

(block
  (class_definition
    body: (block)? @class.inside) @class.around)

(decorated_definition
  definition: (class_definition
    body: (block)? @class.inside)) @class.around

(parameters
  ((_) @parameter.inside . ","? @parameter.around) @parameter.around)
  
(lambda_parameters
  ((_) @parameter.inside . ","? @parameter.around) @parameter.around)

(argument_list
  ((_) @parameter.inside . ","? @parameter.around) @parameter.around)

(comment) @comment.inside

(comment)+ @comment.around

((function_definition
   name: (identifier) @_name
   body: (block)? @test.inside) @test.around
 (#match? @_name "^test_"))

(list
  (_) @entry.around)

(tuple
  (_) @entry.around)

(set
  (_) @entry.around)

(pair
  (_) @entry.inside) @entry.around
