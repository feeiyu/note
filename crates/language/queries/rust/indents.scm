["(" "[" "{"] @indent.start
(line_comment) @indent.comment
(block_comment) @indent.comment
(string_literal) @indent.ignore
(raw_string_literal) @indent.ignore
