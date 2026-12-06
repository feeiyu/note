["(" "[" "{"] @indent.start
[(if_statement "if" @indent.header (block)? @indent.body)
 (elseif_clause "elseif" @indent.header (block)? @indent.body)
 (while_statement "while" @indent.header (block)? @indent.body)
 (for_statement ["for" "parfor"] @indent.header (block)? @indent.body)
 (function_definition "function" @indent.header (block)? @indent.body)
 (class_definition "classdef" @indent.header)
 (switch_statement "switch" @indent.header)
 (case_clause "case" @indent.header)]
["else" "otherwise" "try" "catch" "methods" "properties" "events"
 "enumeration" "arguments" "spmd"] @indent.start
["end" "endfunction"] @indent.end
(ERROR ["if" "elseif" "while" "for" "parfor" "function" "classdef" "switch" "case"] @indent.header)
(comment) @indent.comment
(string) @indent.ignore
