; Project-local query using note's capture vocabulary.
(comment) @comment
(string) @string
(number) @number
(function_call name: (identifier) @function)
(function_definition name: (identifier) @function)
["arguments" "break" "case" "catch" "classdef" "continue" "else"
 "elseif" "end" "endfunction" "enumeration" "events" "for" "function"
 "global" "if" "methods" "otherwise" "parfor" "persistent" "properties"
 "return" "spmd" "switch" "try" "while"] @keyword
["(" ")" "[" "]" "{" "}"] @punctuation.bracket
["," ";" "."] @punctuation.delimiter
["=" "+" "-" "*" "/" "\\" "^" ".*" "./" ".\\" ".^" "==" "~="
 "<" ">" "<=" ">=" "&" "&&" "|" "||" "~" ":"] @operator
