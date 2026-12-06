; Defaults precede explicit language overrides; the highlighter deduplicates
; identical content ranges, keeping the last matching language.
((script_element (raw_text) @injection.content)
 (#set! injection.language "javascript"))
((script_element
  (start_tag (attribute
    (attribute_name) @_name
    (quoted_attribute_value (attribute_value) @injection.language)))
  (raw_text) @injection.content)
 (#eq? @_name "lang"))
((script_element
  (start_tag (attribute
    (attribute_name) @_name
    (attribute_value) @injection.language))
  (raw_text) @injection.content)
 (#eq? @_name "lang"))
((style_element (raw_text) @injection.content)
 (#set! injection.language "css"))
((style_element
  (start_tag (attribute
    (attribute_name) @_name
    (quoted_attribute_value (attribute_value) @injection.language)))
  (raw_text) @injection.content)
 (#eq? @_name "lang"))
((style_element
  (start_tag (attribute
    (attribute_name) @_name
    (attribute_value) @injection.language))
  (raw_text) @injection.content)
 (#eq? @_name "lang"))
((interpolation (raw_text) @injection.content)
 (#set! injection.language "javascript"))
((directive_attribute
  (quoted_attribute_value (attribute_value) @injection.content))
 (#set! injection.language "javascript"))
