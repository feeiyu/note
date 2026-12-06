; JSON-form commands are arrays; shell-form instructions use continuations.
"[" @indent.start
(line_continuation) @indent.continue
; Before Enter supplies the newline, the trailing escape is still shell text.
((shell_command) @indent.continue
 (#match? @indent.continue "\\\\$"))
[(double_quoted_string) (single_quoted_string) (json_string) (heredoc_block)] @indent.ignore
(comment) @indent.comment
