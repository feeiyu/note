"(" @indent.start
; Only block-opening commands indent after their closing parenthesis.
[(if_command) (elseif_command) (else_command) (foreach_command)
 (while_command) (function_command) (macro_command) (block_command)] @indent.start
[(quoted_argument) (bracket_argument)] @indent.ignore
[(line_comment) (bracket_comment)] @indent.comment
