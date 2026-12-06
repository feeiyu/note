["[" "{"] @indent.start
; A key inside "- key:" establishes its own indentation column.
(block_mapping_pair ":" @indent.start) @indent.anchor
(block_sequence_item "-" @indent.start)
(block_scalar ["|" ">"] @indent.start)
[(double_quote_scalar) (single_quote_scalar) (string_scalar)] @indent.ignore
(comment) @indent.comment
