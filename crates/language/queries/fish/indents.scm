[(if_statement "if" @indent.header)
 (else_if_clause "if" @indent.header)
 (while_statement "while" @indent.header)
 (for_statement "for" @indent.header)
 (function_definition "function" @indent.header)
 (switch_statement "switch" @indent.header)
 (case_clause "case" @indent.header)]
["begin" "else" "("] @indent.start
"end" @indent.end
(ERROR ["if" "while" "for" "function" "switch" "case"] @indent.header)
(comment) @indent.comment
[(double_quote_string) (single_quote_string)] @indent.ignore
