["(" "[" "{" "then" "do" "else" "repeat"] @indent.start
(function_declaration parameters: (parameters) @indent.start)
(function_definition parameters: (parameters) @indent.start)
(ERROR "function" (parameters) @indent.start)
(comment) @indent.comment
(string) @indent.ignore
