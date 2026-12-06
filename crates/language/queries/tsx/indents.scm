["(" "[" "{"] @indent.start
(jsx_opening_element) @indent.start
(jsx_element (jsx_opening_element) @indent.start (jsx_closing_element) @indent.end)
(comment) @indent.comment
[(string) (template_string) (jsx_text)] @indent.ignore
