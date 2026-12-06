["{" "["] @indent.start
(begin) @indent.start
(generic_environment (begin) @indent.start (end) @indent.end)
[(line_comment) (block_comment) (comment)] @indent.comment
; Literal environments must not treat braces or commands as structural input.
[(verbatim_environment) (listing_environment) (minted_environment)
 (comment_environment)] @indent.ignore
