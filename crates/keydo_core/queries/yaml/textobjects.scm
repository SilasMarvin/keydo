(comment) @comment.inside

(comment)+ @comment.around

(block_mapping_pair
  (_) @entry.inside) @entry.around

(block_sequence_item
  (_) @entry.inside) @entry.around

(flow_pair
  (_) @entry.inside) @entry.around

(flow_sequence
  (_) @entry.around)
