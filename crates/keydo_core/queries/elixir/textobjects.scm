; Only the first and last child: capturing each takes time that grows with their square.

; Function heads and guards have no body at all, so `keywords` and `do_block` nodes are both optional
((call
   target: (identifier) @_keyword
   (arguments
     [
       (call
         (arguments (_)? @parameter.inside))
       ; function has a guard
       (binary_operator
         left:
           (call
             (arguments (_)? @parameter.inside)))
     ]
     ; body is "do: body" instead of a do-block
     (keywords
       (pair
         value: (_) @function.inside))?)?
   (do_block "do" . (_) @function.inside (_)? @function.inside . "end")?)
 (#match? @_keyword "^(def|defdelegate|defguard|defguardp|defmacro|defmacrop|defn|defnp|defp)$")) @function.around

(anonymous_function
  (stab_clause right: (body) @function.inside)) @function.around

((call
   target: (identifier) @_keyword
   (do_block "do" . (_) @class.inside (_)? @class.inside . "end")?)
 (#match? @_keyword "^(defmodule|defprotocol|defimpl)$")) @class.around

((call
  target: (identifier) @_keyword
  (arguments ((string) . (_)?))
  (do_block "do" . (_) @test.inside (_)? @test.inside . "end")?)
 (#match? @_keyword "^(test|describe)$")) @test.around

(comment)+ @comment.around @comment.inside

(list
  (_) @entry.around)

(list
  (keywords
    (pair) @entry.around))
