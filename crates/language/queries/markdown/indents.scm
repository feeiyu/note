; Preserve indentation for Markdown source: list/quote continuation is not
; an extra indent level. Delegate only the contents of fenced code blocks.
(fenced_code_block
 (info_string (language) @indent.language)
 (code_fence_content) @indent.content)
