; Commands are both named nodes and specialized anonymous tokens.
((_) @keyword
  (#match? @keyword "^\\\\[A-Za-z]+\\*?$"))
(command_name) @function
[(line_comment) (block_comment) (comment)] @comment
[(path) (uri)] @string
["{" "}" "[" "]" "(" ")"] @punctuation.bracket
["$" "$$" "\\(" "\\)" "\\[" "\\]" "^" "_"] @operator
["\\begin" "\\end" "\\documentclass" "\\usepackage" "\\section"
 "\\subsection" "\\subsubsection" "\\chapter" "\\title" "\\author"
 "\\item" "\\label" "\\ref" "\\cite" "\\text"] @keyword
