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
}
