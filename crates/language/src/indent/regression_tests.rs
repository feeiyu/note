use crate::{code, code_newline_edit};

fn enter(source: &str, language: &str, tab_size: usize, eol: &str) -> crate::LineEdit {
    let (before, after) = source.split_once('¦').expect("one caret marker");
    let source = format!("{before}{after}");
    code_newline_edit(
        &source,
        before.len(),
        language,
        0,
        tab_size,
        &" ".repeat(tab_size),
        eol,
    )
}

#[test]
fn every_added_language_has_a_deliberate_newline_policy() {
    let cases = [
        ("json", "{¦}", "\n    \n"),
        ("yaml", "root:¦", "\n    "),
        ("toml", "values = [¦]", "\n    \n"),
        ("xml", "<root>¦</root>", "\n    \n"),
        ("typescript", "function f() {¦}", "\n    \n"),
        ("tsx", "const view = <Panel>¦</Panel>;", "\n    \n"),
        ("html", "<div>¦</div>", "\n    \n"),
        ("css", ".box {¦}", "\n    \n"),
        ("vue", "<template>¦</template>", "\n    \n"),
        ("go", "func f() {¦}", "\n    \n"),
        ("java", "class Example {¦}", "\n    \n"),
        ("csharp", "class Example {¦}", "\n    \n"),
        ("sql", "BEGIN¦", "\n    "),
        ("dockerfile", "RUN echo hello \\¦", "\n    "),
        ("cmake", "if(TRUE)¦", "\n    "),
        ("makefile", "all: input.o¦", "\n\t"),
        ("php", "function f() {¦}", "\n    \n"),
        ("kotlin", "fun f() {¦}", "\n    \n"),
        ("swift", "func f() {¦}", "\n    \n"),
        ("dart", "void f() {¦}", "\n    \n"),
        ("ruby", "if ready¦", "\n    "),
        ("lua", "if ready then¦", "\n    "),
        ("powershell", "if ($ready) {¦}", "\n    \n"),
        ("batch", "if exist file.txt (¦)", "\n    \n"),
        ("fish", "if test -e file¦", "\n    "),
        ("matlab", "if x > 0¦", "\n    "),
        ("markdown", "# Heading¦", "\n"),
        ("latex", "\\begin{itemize}¦\\end{itemize}", "\n    \n"),
        ("diff", "+if true {¦", "\n"),
    ];
    assert_eq!(cases.len(), code::configs().len() - 7);
    let mut failures = Vec::new();
    for (language, source, expected) in cases {
        let edit = enter(source, language, 4, "\n");
        if edit.text != expected {
            failures.push(format!(
                "{language}: {source:?}: {:?} != {expected:?}",
                edit.text
            ));
        }
        let config = code::configs().iter().find(|c| c.name == language).unwrap();
        for alias in &config.aliases {
            assert_eq!(
                enter(source, &format!("{} extra", alias.to_uppercase()), 4, "\n").text,
                edit.text,
                "{alias}"
            );
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn syntax_not_punctuation_alone_controls_indentation() {
    let mut failures = Vec::new();
    for (language, source, expected) in [
        ("python", "async def f(\n    a: int,\n):¦", "\n  "),
        ("python", "if data == {'key':¦}", "\n"),
        ("python", "if test('中:文'): # :¦", "\n  "),
        ("python", "if ready: run()¦", "\n"),
        ("rust", "fn get<'a>(arg: &'a str) {¦}", "\n  \n"),
        ("rust", "let s = r##\"含有 \" 与 {¦\n\"##;", "\n"),
        ("rust", "fn f() { /* 中文 */¦}", "\n  \n"),
        ("javascript", "const s = `prefix ${value} {¦`;", "\n"),
        ("sql", "case when x then y end¦", "\n"),
        ("html", "<p data-x='>'>¦</p>", "\n  \n"),
        ("html", "<!-- <script> -->\n<div>¦</div>", "\n  \n"),
        ("yaml", "root: value¦", "\n"),
        ("yaml", "url: https://example.com¦", "\n"),
        ("yaml", "- key:¦", "\n    "),
        ("yaml", "message: |¦", "\n  "),
        ("yaml", "message: |\n  literal:¦\n", "\n  "),
        ("toml", "[section]¦", "\n"),
        ("toml", "[[products]]¦", "\n"),
        ("xml", "<root/>¦", "\n"),
        ("html", "<br>¦", "\n"),
        ("html", "<IMG src=\"x\">¦", "\n"),
        ("html", "<div/>¦", "\n"),
        ("html", "<div>text</div>¦", "\n"),
        ("html", "<div\n  class=\"box\">¦</div>", "\n    \n  "),
        ("vue", "<Component />¦", "\n"),
        ("tsx", "const view = <Panel />;¦", "\n"),
        ("cmake", "message(STATUS \"hello\")¦", "\n"),
        ("cmake", "endif()¦", "\n"),
        ("cmake", "function(greet name)¦", "\n  "),
        ("cmake", "foreach(item IN LISTS items)¦", "\n  "),
        ("cmake", "if(\n  TRUE)¦", "\n    "),
        ("makefile", "VALUE := words¦", "\n"),
        ("makefile", "  all:¦", "\n\t"),
        ("makefile", "all:\n\techo hello¦", "\n\t"),
        ("dockerfile", "FROM alpine:3¦", "\n"),
        ("dockerfile", "RUN echo first \\¦\n  && echo next", "\n  "),
        (
            "dockerfile",
            "RUN echo first \\\n  && echo second \\¦",
            "\n  ",
        ),
        ("ruby", "puts value if ready¦", "\n"),
        ("ruby", "def greet(name)¦", "\n  "),
        ("ruby", "if ready; puts value; end¦", "\n"),
        ("ruby", "if ready then puts value¦\nend", "\n"),
        ("ruby", "def greet; puts 'hello'¦\nend", "\n"),
        ("ruby", "items.each do |item|¦", "\n  "),
        ("lua", "function greet(name)¦", "\n  "),
        ("lua", "call(name)¦", "\n"),
        ("fish", "function greet --argument-names name¦", "\n  "),
        ("fish", "for item in a b c¦", "\n  "),
        ("fish", "echo if¦", "\n"),
        ("matlab", "function y = greet(x)¦", "\n  "),
        ("matlab", "for k = 1:10¦", "\n  "),
        ("matlab", "if x, disp(x); end¦", "\n"),
        ("matlab", "if x, disp(x)¦\nend", "\n"),
        ("matlab", "if any(x, 1)¦", "\n  "),
        ("matlab", "if strcmp(x, 'a,b')¦", "\n  "),
        ("markdown", "  - item¦", "\n  "),
        ("diff", "  + {¦", "\n  "),
        ("latex", "\\section{Title}¦", "\n"),
    ] {
        let edit = enter(source, language, 2, "\n");
        if edit.text != expected {
            failures.push(format!(
                "{language}: {source:?}: {:?} != {expected:?}",
                edit.text
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn indent_budget_preserves_context_or_falls_back_without_scanning_a_suffix() {
    let source = "const X: u32 = 1;\n".repeat(1000) + "fn main() {¦}";
    assert_eq!(enter(&source, "rust", 2, "\n").text, "\n  \n");
    let source = "/*\n".to_string() + &"x".repeat(crate::MAX_INDENT_BYTES) + "\n  {¦}";
    assert_eq!(enter(&source, "rust", 2, "\n").text, "\n  ");
    assert!(super::indent_trigger("中文", 1, "rust").is_none());
}

#[test]
fn comments_and_multiline_literals_do_not_open_blocks() {
    for (language, source) in [
        ("json", "{\"text\": \"{¦\"}"),
        ("yaml", "text: \"{¦\""),
        ("toml", "text = \"\"\"first\n  [¦\n\"\"\""),
        ("xml", "<!--\n  <root>¦\n-->"),
        ("typescript", "const text = `first\n  {¦\n`;"),
        ("tsx", "const text = `first\n  {¦\n`;"),
        ("html", "<!--\n  <div>¦\n-->"),
        ("css", "/*\n  {¦\n*/"),
        ("vue", "<!--\n  <div>¦\n-->"),
        ("go", "var text = `first\n  {¦\n`"),
        ("java", "/*\n  {¦\n*/"),
        ("csharp", "var text = @\"first\n  {¦\n\";"),
        ("sql", "/*\n  BEGIN¦\n*/"),
        ("dockerfile", "# RUN echo \\¦"),
        ("cmake", "#[[\n  if(TRUE)¦\n]]"),
        ("makefile", "# all:¦"),
        ("php", "/*\n  {¦\n*/"),
        ("kotlin", "val text = \"\"\"first\n  {¦\n\"\"\""),
        ("swift", "let text = \"\"\"\n  {¦\n\"\"\""),
        ("dart", "var text = '''first\n  {¦\n''';"),
        ("ruby", "text = \"first\n  if ready¦\n\""),
        ("lua", "local text = [[first\n  do¦\n]]"),
        ("powershell", "<#\n  {¦\n#>"),
        ("batch", "REM if exist file (¦"),
        ("fish", "# if test -e file¦"),
        ("matlab", "% if x > 0¦"),
        ("latex", "\\begin{verbatim}\n  {¦\n\\end{verbatim}"),
    ] {
        let before = source.split_once('¦').unwrap().0;
        let line = before.rsplit('\n').next().unwrap();
        let expected = format!(
            "\n{}",
            line.chars()
                .take_while(|c| matches!(c, ' ' | '\t'))
                .collect::<String>()
        );
        assert_eq!(
            enter(source, language, 4, "\n").text,
            expected,
            "{language}: {source}"
        );
    }
    // A trailing comment is allowed; a real statement/string after an opener isn't.
    assert_eq!(
        enter("function f() { /* note */¦}", "ts", 4, "\n").text,
        "\n    \n"
    );
    assert_eq!(enter("function f() { \"text\"¦}", "ts", 4, "\n").text, "\n");
}

#[test]
fn embedded_languages_and_source_coordinates_survive_newlines() {
    for (language, source, expected) in [
        ("html", "<script>\nif (ready) {¦}\n</script>", "\n  \n"),
        ("html", "<script>¦const count = 1;</script>", "\n  "),
        ("html", "<style>\n.box {¦}\n</style>", "\n  \n"),
        (
            "vue",
            "<script lang=\"ts\">\nfunction greet(): void {¦}\n</script>",
            "\n  \n",
        ),
        (
            "vue",
            "<script lang=tsx>\nconst view = <Panel>¦</Panel>;\n</script>",
            "\n  \n",
        ),
        ("vue", "<style lang=\"css\">\n.box {¦}\n</style>", "\n  \n"),
        ("vue", "<script lang=\"unknown\">\n  {¦}\n</script>", "\n  "),
        ("markdown", "```json\n{¦}\n```\n", "\n  \n"),
        ("markdown", "```unknown\n  {¦}\n```\n", "\n  "),
    ] {
        assert_eq!(
            enter(source, language, 2, "\n").text,
            expected,
            "{language}: {source}"
        );
    }
    let source = ">   <div></div>";
    let edit = code_newline_edit(source, ">   <div>".len(), "HTML", 1, 2, "  ", "\r\n");
    assert_eq!(edit.text, "\r\n>     \r\n>   ");
    assert_eq!(edit.caret, "\r\n>     ".len());
    let edit = enter("  {¦   }", "json", 2, "\r\n");
    assert_eq!(edit.text, "\r\n    \r\n  ");
    assert_eq!(edit.range.len(), 3);
    assert_eq!(edit.caret, 6);
}
