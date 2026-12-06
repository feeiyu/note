["(" "[" "{"] @indent.start
; Header keywords allow their condition/name/arguments before the newline.
[(if "if" @indent.header consequence: (then)? @indent.body)
 (unless "unless" @indent.header consequence: (then)? @indent.body)
 (elsif "elsif" @indent.header consequence: (then)? @indent.body)
 (while "while" @indent.header body: (do)? @indent.body)
 (until "until" @indent.header body: (do)? @indent.body)
 (for "for" @indent.header body: (do)? @indent.body)
 (method "def" @indent.header body: (_)? @indent.body)
 (singleton_method "def" @indent.header body: (_)? @indent.body)
 (class "class" @indent.header body: (_)? @indent.body)
 (module "module" @indent.header body: (_)? @indent.body)
 (case "case" @indent.header) (when "when" @indent.header)]
["do" "then" "else" "begin" "ensure"] @indent.start
(do_block parameters: (block_parameters) @indent.start)
(block parameters: (block_parameters) @indent.start)
"end" @indent.end
; An unfinished header often lives in an ERROR until its "end" is entered.
(ERROR ["if" "unless" "elsif" "while" "until" "for" "def" "class" "module" "case" "when"] @indent.header)
(comment) @indent.comment
[(string) (heredoc_body) (regex) (string_array)] @indent.ignore
