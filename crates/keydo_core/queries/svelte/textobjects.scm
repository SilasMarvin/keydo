; Only the first and last child: capturing each takes time that grows with their square.
(element (start_tag) . (_) @xml-element.inside (_)? @xml-element.inside . (end_tag))

(element) @xml-element.around

(comment) @comment.inside

(comment) @comment.around

(snippet_block
  parameters: (snippet_parameters) @parameter.inside) @function.around

(snippet_name) @function.inside
