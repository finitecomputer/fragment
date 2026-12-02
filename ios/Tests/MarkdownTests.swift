import SwiftUI
import Testing
@testable import Fragment

struct MarkdownTests {
    @Test func partialCodeFenceStaysCodeDuringStreaming() {
        let partial = MarkdownBlock.parse("Hello\n\n```swift\nlet value = 1")
        #expect(partial.count == 2)
        #expect(partial.last?.kind == .code("swift"))
        let completed = MarkdownBlock.parse("Hello\n\n```swift\nlet value = 1\n```\n\nNext")
        #expect(completed[1] == partial[1])
        #expect(completed.last?.text == "Next")
    }
    @Test func headingListQuoteAndInlineMarkdownStayNative() {
        let blocks = MarkdownBlock.parse("## Title\n\n- First\n- **Second**\n\n> A thought")
        #expect(blocks.map(\.kind) == [.heading, .paragraph, .quote])
        #expect(blocks[1].text == "• First\n• **Second**")
    }
    /// A pipe table, as the web reads one (cell/markdown.mjs): its header,
    /// its separator's alignment, a cell per column in every row; even right
    /// after a paragraph line, and up to the first line with no pipe.
    @Test func pipeTablesAreTablesAsTheWebReadsThem() {
        let blocks = MarkdownBlock.parse("Each as a decimal:\n| Fraction | Decimal |\n|---|--:|\n| 1/16 | 0.0625 |\n| 1/8 |\nAfter")
        #expect(blocks.count == 3)
        #expect(blocks[0].text == "Each as a decimal:")
        guard case .table(let table) = blocks[1].kind else { Issue.record("no table"); return }
        #expect(table.header == ["Fraction", "Decimal"])
        #expect(table.align == [.leading, .trailing])
        #expect(table.rows == [["1/16", "0.0625"], ["1/8", ""]])
        #expect(blocks[2].text == "After")
    }
    /// An escaped pipe, and one in a code span, are a cell's text.
    @Test func escapedAndCodePipesStayInTheirCell() {
        #expect(MarkdownTable.cells("| a \\| b | `c | d` |") == ["a | b", "`c | d`"])
    }
    /// No table: a separator of another count, or without dashes, or one
    /// still to come as a reply streams in.
    @Test func notQuiteTablesStayText() {
        for text in ["| a | b |\n|---|", "| a | b |\n| c | d |", "| a | b |"] {
            #expect(MarkdownBlock.parse(text).allSatisfy { $0.kind == .paragraph }, "\(text)")
        }
    }
    /// Past its cell limit, a table shows as its text.
    @Test func aHugeTableIsItsText() {
        let rows = (0...MarkdownTable.cellsMax).map { "| \($0) | x |" }.joined(separator: "\n")
        let blocks = MarkdownBlock.parse("| a | b |\n|---|---|\n" + rows)
        #expect(blocks.count == 1 && blocks[0].kind == .paragraph)
    }
    /// A table as wide as one can be, one with Markdown in its cells, and
    /// malformed ones: each read without a word lost, past what the web
    /// leaves out too (a row's cells past its header's columns).
    @Test func wideMarkedAndMalformedTablesKeepTheirWords() {
        // 64 columns is a table; 65 is its text, whole
        let wide = (1...64).map { "c\($0)" }
        let row = "| " + wide.joined(separator: " | ") + " |"
        guard case .table(let table) = MarkdownBlock.parse(row + "\n|" + String(repeating: "---|", count: 64) + "\n" + row).first?.kind else {
            Issue.record("no wide table"); return
        }
        #expect(table.header == wide && table.rows == [wide])
        let wider = "| " + (1...65).map { "c\($0)" }.joined(separator: " | ") + " |\n|" + String(repeating: "---|", count: 65)
        #expect(MarkdownBlock.parse(wider).map(\.text) == [wider])
        // Markdown in cells is the cell's text, for its own spans to draw
        let marked = MarkdownBlock.parse("| **Bold** | `a|b` | [link](https://example.com) |\n|:-:|---|--:|\n| *it* \\| ok | ~~gone~~ | 3 |")
        guard case .table(let cells) = marked.first?.kind else { Issue.record("no marked table"); return }
        #expect(cells.header == ["**Bold**", "`a|b`", "[link](https://example.com)"])
        #expect(cells.align == [.center, .leading, .trailing])
        #expect(cells.rows == [["*it* | ok", "~~gone~~", "3"]])
        // malformed: short and long rows; a separator of another count, or a
        // code span left open, keep their text; a blank line ends a table
        guard case .table(let ragged) = MarkdownBlock.parse("| a | b |\n|---|---|\n| 1 |\n| 1 | 2 | 3 |").first?.kind else {
            Issue.record("no ragged table"); return
        }
        #expect(ragged.rows == [["1", ""], ["1", "2"]])
        for text in ["| a | b | c |\n|---|---|\n| 1 | 2 | 3 |", "| `open | b |\n|---|---|\n| 1 | 2 |", "|\n|:|\n||"] {
            #expect(MarkdownBlock.parse(text).map(\.text) == [text], "\(text)")
        }
        let ended = MarkdownBlock.parse("| a |\n|---|\n| 1 |\n\n| 2 |")
        #expect(ended.count == 2 && ended[1].kind == .paragraph && ended[1].text == "| 2 |")
    }
    /// A table's rows end at another block, as the web's do: a heading
    /// right after one keeps its words, pipe and all; and a list item, a
    /// heading, a quote or an indented line never starts one.
    @Test func blocksEndATableAndNeverStartOne() {
        let blocks = MarkdownBlock.parse("| a |\n|---|\n| 1 |\n## Next steps | Retry safely\n> quoted | too")
        #expect(blocks.map(\.kind) == [.table(MarkdownTable(rows: ["| a |", "|---|", "| 1 |"])!), .heading, .quote])
        #expect(blocks.dropFirst().map(\.text) == ["Next steps | Retry safely", "quoted | too"])
        for text in ["- a | b\n|---|---|", "## a | b\n|---|---|", "> a | b\n|---|---|", "    a | b\n|---|---|"] {
            #expect(!MarkdownBlock.parse(text).contains { if case .table = $0.kind { true } else { false } }, "\(text)")
        }
        // a heading as this reads one, past six marks; a list's marker is
        // ASCII digits alone, as the web's is
        let deep = MarkdownBlock.parse("| a |\n|---|\n| 1 |\n####### Next steps | Retry safely")
        #expect(deep.map(\.kind).last == .heading && deep.last?.text == "Next steps | Retry safely")
        guard case .table(let arabic) = MarkdownBlock.parse("\u{661}. Step | Status\n|---|---|").first?.kind else {
            Issue.record("no table under a non-ASCII digit"); return
        }
        #expect(arabic.header == ["\u{661}. Step", "Status"])
    }
    /// A table's links are its cells' as drawn, so Copy Link and Share Link
    /// take the link a tap opens, never a row's pipes and the next cell.
    @Test func aTablesLinksAreItsCells() {
        let text = "|https://example.com/docs|ready|\n|---|---|\n|[Guide](https://example.com/guide)|https://example.com/b|"
        #expect(MessageLinks.find(in: text, markdown: true).map(\.absoluteString)
                == ["https://example.com/docs", "https://example.com/guide", "https://example.com/b"])
    }
    /// A cell that wraps makes its row as tall as its lines: the table grows
    /// with a long cell, never drawing its words over the rows around it.
    @MainActor @Test func aLongCellMakesItsRowAsTallAsItsLines() {
        func height(_ cell: String) -> CGFloat {
            UIHostingController(rootView: MarkdownText(text: "| Bag | Contents |\n|---|---|\n| Daypack | \(cell) |\n| Car | Chairs |"))
                .sizeThatFits(in: CGSize(width: 390, height: CGFloat.greatestFiniteMagnitude)).height
        }
        let long = Array(repeating: "a light jacket, two litres of water,", count: 6).joined(separator: " ")
        #expect(height(long) - height("Sunscreen") > 60)
    }
}
