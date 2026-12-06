["(" "{" "then" "do" "else"] @indent.start
(comment) @indent.comment
(string) @indent.ignore
(raw_string) @indent.ignore
(heredoc_body) @indent.ignore
