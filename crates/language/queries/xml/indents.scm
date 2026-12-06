; EmptyElemTag (<item/>) and processing instructions do not open a body.
(STag) @indent.start
(element (STag) @indent.start (ETag) @indent.end)
(Comment) @indent.comment
[(AttValue) (CData)] @indent.ignore
