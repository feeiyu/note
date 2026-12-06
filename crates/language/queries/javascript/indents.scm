["(" "[" "{"] @indent.start
(comment) @indent.comment
(string) @indent.ignore
(template_string) @indent.ignore
