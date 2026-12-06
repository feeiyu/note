; Parenthesized command groups, not quoted text or REM comments.
"(" @indent.start
(comment) @indent.comment
(string) @indent.ignore
