// SPDX-License-Identifier: AGPL-3.0-only
// The printed book. The seller's words come as data (`book.json`) and are
// set as strings: nothing a file contains is ever read as Typst.
#let book = json("book.json")
#let paper = sys.inputs.paper

#set document(title: book.title, author: book.author, date: datetime(
  year: int(book.date.slice(0, 4)),
  month: int(book.date.slice(5, 7)),
  day: int(book.date.slice(8, 10)),
))
#set text(
  font: json("fonts.json"),
  size: 11pt,
  lang: book.language.split("-").first(),
  dir: if book.from_right { rtl } else { ltr },
)
#set page(
  paper: paper,
  margin: (x: 28mm, top: 25mm, bottom: 28mm),
  numbering: "1",
)
#set par(leading: 0.72em, spacing: 1.1em, justify: false)
#show heading: set text(hyphenate: false)
#show heading: set block(above: 1.6em, below: 0.9em)
#show heading.where(level: 1): set text(size: 1.5em)
#show heading.where(level: 1): set block(above: 0pt, below: 1.4em)
#show link: set text(fill: rgb("#1a4480"))
#show raw: set text(font: ("DejaVu Sans Mono", ..json("fonts.json")))

#let name(i) = {
  let p = book.pictures.at(i)
  "p" + str(i) + if p.png { ".png" } else { ".jpg" }
}

#let runs(list) = for r in list {
  if "note" in r {
    footnote(runs(r.note))
  } else {
    // a new line inside a paragraph
    let words = r.text.split("\n").map(line => [#line]).join(linebreak())
    if r.code { words = raw(r.text) }
    if r.bold { words = strong(words) }
    if r.italic { words = emph(words) }
    if r.raised { words = super(words) }
    if r.lowered { words = sub(words) }
    if "to" in r {
      words = link(
        if r.to.starts-with("#") { label("c" + r.to.slice(1)) } else { r.to },
        words,
      )
    }
    words
  }
}

#let blocks(list) = for b in list {
  if b.is == "heading" {
    heading(level: b.level, outlined: false, runs(b.runs))
  } else if b.is == "paragraph" {
    par(runs(b.runs))
  } else if b.is == "list" {
    if b.from == none { std.list(..b.items.map(blocks)) } else {
      enum(start: b.from, ..b.items.map(blocks))
    }
  } else if b.is == "quote" {
    quote(block: true, blocks(b.blocks))
  } else if b.is == "code" {
    block(width: 100%, raw(block: true, b.text))
  } else if b.is == "table" {
    let cells = row => row.map(runs)
    set text(size: 0.9em)
    table(
      columns: b.rows.first().len(),
      stroke: 0.5pt + luma(60%),
      ..if b.header { (table.header(..cells(b.rows.first()).map(strong)),) } else {
        cells(b.rows.first())
      },
      ..b.rows.slice(1).map(cells).flatten(),
    )
  } else if b.is == "picture" {
    let i = b.picture.here
    let p = book.pictures.at(i)
    // 150 dots an inch, never wider or higher than the page
    layout(room => {
      let wide = calc.min(p.width * 0.48pt, room.width, 190mm * p.width / p.height)
      align(center, image(name(i), width: wide, alt: b.alt))
    })
  } else if b.is == "page" {
    page(margin: 8mm, numbering: none, image(
      name(b.picture.here),
      width: 100%,
      height: 100%,
      fit: "contain",
      alt: b.alt,
    ))
  } else if b.is == "rule" {
    align(center, line(length: 30%, stroke: 0.5pt + luma(60%)))
  }
}

#if book.cover != none {
  page(margin: 0pt, numbering: none, image(
    name(book.cover),
    width: 100%,
    height: 100%,
    fit: "contain",
    alt: book.title,
  ))
}
#page(numbering: none, align(center, {
  set par(justify: false)
  v(1fr)
  text(size: 2.2em, weight: "bold", hyphenate: false, book.title)
  if book.subtitle != "" {
    parbreak()
    text(size: 1.3em, book.subtitle)
  }
  v(1.5em)
  text(size: 1.2em, book.author)
  v(2fr)
  if book.imprint != "" { text(size: 0.85em, book.imprint) }
}))
#outline(title: book.contents, depth: 1)
#for (i, c) in book.chapters.enumerate() {
  pagebreak(weak: true)
  counter(footnote).update(0)
  [#heading(level: 1, c.title) #label("c" + str(i))]
  blocks(c.blocks)
}
