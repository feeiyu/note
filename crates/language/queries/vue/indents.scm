((start_tag (tag_name) @_tag) @indent.start
 (#not-match? @_tag "(?i)^(area|base|br|col|embed|hr|img|input|link|meta|param|source|track|wbr)$"))
((element
 (start_tag (tag_name) @_tag) @indent.start
 (end_tag) @indent.end)
 (#not-match? @_tag "(?i)^(area|base|br|col|embed|hr|img|input|link|meta|param|source|track|wbr)$"))
(template_element (start_tag) @indent.start (end_tag) @indent.end)
(script_element (start_tag) @indent.start (end_tag) @indent.end)
(style_element (start_tag) @indent.start (end_tag) @indent.end)
(comment) @indent.comment
(quoted_attribute_value) @indent.ignore
((script_element (raw_text) @indent.content)
 (#set! indent.language "javascript"))
((script_element
 (start_tag (attribute (attribute_name) @_name
  (quoted_attribute_value (attribute_value) @indent.language)))
 (raw_text) @indent.content)
 (#eq? @_name "lang"))
((script_element
 (start_tag (attribute (attribute_name) @_name (attribute_value) @indent.language))
 (raw_text) @indent.content)
 (#eq? @_name "lang"))
((style_element (raw_text) @indent.content)
 (#set! indent.language "css"))
((style_element
 (start_tag (attribute (attribute_name) @_name
  (quoted_attribute_value (attribute_value) @indent.language)))
 (raw_text) @indent.content)
 (#eq? @_name "lang"))
((style_element
 (start_tag (attribute (attribute_name) @_name (attribute_value) @indent.language))
 (raw_text) @indent.content)
 (#eq? @_name "lang"))
