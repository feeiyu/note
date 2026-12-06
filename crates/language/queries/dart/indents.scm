["(" "[" "{"] @indent.start
[(comment) (block_comment) (documentation_comment) (documentation_block_comment)] @indent.comment
(string_literal) @indent.ignore
