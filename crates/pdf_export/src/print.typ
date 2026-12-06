// Trusted print layout. All values in sys.inputs.body are data, never markup.
#set page(paper: "a4", margin: 18mm)
#set text(font: sys.inputs.fonts, size: 10.5pt)
#set par(leading: 0.55em)
#show raw: set text(font: sys.inputs.mono)
#show raw.where(block: true): block.with(fill: luma(247), inset: 7pt, width: 100%, radius: 3pt)
#show link: set text(fill: rgb("#225b9a"))

// Raw text normally breaks only between words. A zero-width inline box
// supplies a layout-only break: no invisible character is copied from the PDF.
#show raw.line: line => {
  show regex("\\S{25,}"): token => token.text.clusters().chunks(8)
    .map(chunk => text(chunk.join())).join(box(width: 0pt))
  line.body
}

#let picture(n) = layout(area => {
  let draw = image.with(n.data, format: n.format, alt: n.alt, fit: "contain")
  let natural = measure(draw())
  let w = if n.width == none { natural.width } else { n.width * 0.75pt }
  let h = if n.height == none { w * (natural.height / natural.width) } else { n.height * 0.75pt }
  let scale = calc.min(1, area.width / w, 220mm / h)
  draw(width: scale * w, height: scale * h)
})

#let render(n) = {
  if type(n) == str { return text(n) }
  let kind = n.kind
  let body() = [#(n.body.map(render).join())]
  if kind == "paragraph" { parbreak(); body(); parbreak() }
  else if kind == "heading" { heading(level: n.level, body()) }
  else if kind == "strong" { strong(body()) }
  else if kind == "emphasis" { emph(body()) }
  else if kind == "underline" { underline(body()) }
  else if kind == "strike" { strike(body()) }
  else if kind == "quote" { block(inset: (left: 8pt), stroke: (left: 1pt + luma(185)), body()) }
  else if kind == "list" {
    let items = n.body.map(render)
    if n.start == none { list(..items) } else { enum(start: n.start, ..items) }
  }
  else if kind == "table" {
    let cells = ()
    for row in n.body {
      let values = row.body.map(render)
      if row.kind == "header" { cells.push(table.header(..values.map(strong))) }
      else { cells += values }
    }
    let aligns = (left, center, right)
    table(columns: n.align.len(), align: (x, y) => aligns.at(n.align.at(x)),
      inset: 4pt, stroke: 0.5pt + luma(180), ..cells)
  }
  else if kind == "link" { link(n.url, body()) }
  else if kind == "code" { raw(n.text, block: n.block, lang: n.lang) }
  else if kind == "image" { picture(n) }
  else if kind == "footnote" { super(n.label) }
  else if kind == "definition" { block([#super(n.label) #body()]) }
  else if kind == "rule" { block(line(length: 100%, stroke: 0.6pt + luma(175))) }
  else if kind == "break" { linebreak() }
  else { body() }
}
#(sys.inputs.body.map(render).join())
