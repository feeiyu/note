["(" "[" "{"] @indent.start
(if_statement ":" @indent.start)
(elif_clause ":" @indent.start)
(else_clause ":" @indent.start)
(for_statement ":" @indent.start)
(while_statement ":" @indent.start)
(function_definition ":" @indent.start)
(class_definition ":" @indent.start)
(try_statement ":" @indent.start)
(except_clause ":" @indent.start)
(finally_clause ":" @indent.start)
(with_statement ":" @indent.start)
(match_statement ":" @indent.start)
(case_clause ":" @indent.start)
(ERROR ":" @indent.start)
(comment) @indent.comment
(string) @indent.ignore
