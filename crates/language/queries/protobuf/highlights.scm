; Project query for tree-sitter-proto 0.6 (the crate does not export queries).
; Keep capture names aligned with the shared Style/theme mapping.
[
  "syntax" "edition" "package" "import" "option"
  "message" "enum" "service" "rpc" "returns"
  "oneof" "map" "extend" "extensions" "group"
  "reserved" "to" "max"
  "optional" "required" "repeated" "stream" "weak" "public"
  "export" "local"
] @keyword

[
  (message_name)
  (enum_name)
  (service_name)
  (message_or_enum_type)
  (key_type)
  (type)
] @type

(rpc_name) @function
(field (identifier) @property)
(map_field (identifier) @property)
(oneof_field (identifier) @property)
(field_option (identifier) @property)
(enum_value_option (identifier) @property)
(option (identifier) @property)
(enum_field (identifier) @constant)
(oneof (identifier) @property)

[(string) (reserved_identifier) (escape_sequence)] @string
[(int_lit) (float_lit)] @number
[(true) (false)] @boolean
(comment) @comment

["(" ")" "[" "]" "{" "}" "<" ">"] @punctuation.bracket
[";" "," "." ":"] @punctuation.delimiter
["=" "-" "+"] @operator
