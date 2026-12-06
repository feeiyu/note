; Project-local query for tree-sitter-kotlin-ng (which ships no queries).
[(line_comment) (block_comment) (shebang)] @comment
[(string_literal) (multiline_string_literal) (character_literal)] @string
(escape_sequence) @string.escape
[(number_literal) (float_literal)] @number
(user_type (identifier) @type)
(class_declaration name: (identifier) @type)
(function_declaration name: (identifier) @function)
(call_expression (identifier) @function)
(variable_declaration (identifier) @property)
["abstract" "actual" "annotation" "as" "as?" "by" "catch" "class"
 "companion" "const" "constructor" "crossinline" "data" "do" "else"
 "enum" "expect" "external" "final" "finally" "for" "fun" "get" "if"
 "import" "in" "infix" "init" "inline" "inner" "interface" "internal"
 "is" "lateinit" "noinline" "object" "open" "operator" "out" "override"
 "package" "private" "protected" "public" "return" "sealed" "set"
 "super" "suspend" "tailrec" "this" "throw" "try" "typealias" "val"
 "var" "vararg" "when" "where" "while"] @keyword
["(" ")" "[" "]" "{" "}"] @punctuation.bracket
["." "," ":" ";"] @punctuation.delimiter
["=" "+" "-" "*" "/" "%" "==" "!=" "===" "!==" "<" ">" "<=" ">="
 "&&" "||" "!" "!!" "?." "?:" ".." "..<" "->"] @operator
