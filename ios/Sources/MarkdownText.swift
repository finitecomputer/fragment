import SwiftUI

// A small native renderer for the chat slice: paragraphs, headings, lists,
// quotes, fenced code and pipe tables. Inline formatting and links are
// Apple's Markdown. Blocks have positional identities so a growing final
// block stays in place.
struct MarkdownBlock: Identifiable, Equatable {
    enum Kind: Equatable { case paragraph, heading, code(String), quote, table(MarkdownTable) }
    let id: Int
    let kind: Kind
    let text: String

    static func parse(_ source: String) -> [MarkdownBlock] {
        var blocks: [MarkdownBlock] = []
        var lines: [String] = []
        var code: String?
        func append(_ kind: Kind) {
            guard !lines.isEmpty else { return }
            blocks.append(MarkdownBlock(id: blocks.count, kind: kind, text: lines.joined(separator: "\n")))
            lines = []
        }
        let all = source.components(separatedBy: "\n")
        var i = 0
        while i < all.count {
            let line = all[i]
            defer { i += 1 }
            if code == nil, MarkdownTable.starts(all, at: i) {
                // its header and separator rows, then its rows: to a blank
                // line, a line with no pipe, or another block (cell/markdown.mjs)
                append(.paragraph)
                var rows = [all[i], all[i + 1]]
                i += 2
                while i < all.count, all[i].contains("|"), !all[i].trimmingCharacters(in: .whitespaces).isEmpty,
                      !MarkdownTable.interrupts(all[i]) { rows.append(all[i]); i += 1 }
                i -= 1
                lines = rows
                if let table = MarkdownTable(rows: rows) { append(.table(table)) } else { append(.paragraph) }
            } else if line.hasPrefix("```") {
                if let language = code { append(.code(language)); code = nil }
                else { append(.paragraph); code = String(line.dropFirst(3)) }
            } else if code != nil { lines.append(line) }
            else if line.trimmingCharacters(in: .whitespaces).isEmpty { append(.paragraph) }
            else if line.hasPrefix("#") {
                let heading = line.drop(while: { $0 == "#" })
                if heading.first == " " {
                    append(.paragraph)
                    lines = [String(heading.dropFirst())]
                    append(.heading)
                } else { lines.append(line) }
            } else if line.hasPrefix("> ") {
                append(.paragraph)
                lines = [String(line.dropFirst(2))]
                append(.quote)
            } else {
                lines.append(line.hasPrefix("- ") || line.hasPrefix("* ") ? "• " + line.dropFirst(2) : line)
            }
        }
        append(code.map(Kind.code) ?? .paragraph)
        return blocks
    }
}

/// A pipe table, read as the web's renderer reads one (cell/markdown.mjs
/// `tableAt`, `cells`, `table`): a row with a pipe over a separator row of
/// as many cells; an escaped pipe, and a pipe in a code span, are text.
/// Its columns align as its separator's colons say. Wider than
/// `columnsMax`, it's no table; with more cells than `cellsMax`, it shows
/// as its text.
struct MarkdownTable: Equatable {
    enum Align: Equatable { case leading, center, trailing }
    static let columnsMax = 64
    static let cellsMax = 8192
    let header: [String]
    let align: [Align]
    let rows: [[String]]

    init?(rows lines: [String]) {
        guard lines.count >= 2 else { return nil }
        let header = Self.cells(lines[0])
        guard header.count * (lines.count - 2) <= Self.cellsMax else { return nil }
        self.header = header
        align = Self.cells(lines[1]).map { $0.hasSuffix(":") ? ($0.hasPrefix(":") ? .center : .trailing) : .leading }
        // a cell per column for each row, whatever it holds
        rows = lines.dropFirst(2).map { line in
            let cells = Self.cells(line)
            return (0..<header.count).map { $0 < cells.count ? cells[$0] : "" }
        }
    }

    /// A line that ends a table's rows (markdown.mjs `interrupts`): a fence,
    /// a heading (any run of `#`, as `parse` reads one, past the web's six),
    /// a rule, a quote, or a list's first item.
    private static let interrupting = try! NSRegularExpression(pattern: #"^ {0,3}(?:`{3,}|~{3,}|#+(?:[ \t]|$)|([-*_])(?:[ \t]*\1){2,}[ \t]*$|>|(?:[-*+]|1[.)])[ \t]+\S)"#)
    /// The blocks the web reads before a table (markdown.mjs `blocks`), past
    /// those: indented code, a comment, any list item (`ITEM`, ASCII digits).
    private static let opening = try! NSRegularExpression(pattern: #"^(?: {4}| {0,3}(?:<!--|(?:[-*+]|[0-9]{1,9}[.)])(?:[ \t]|$)))"#)

    static func interrupts(_ line: String) -> Bool { matches(interrupting, line) }
    private static func matches(_ pattern: NSRegularExpression, _ line: String) -> Bool {
        pattern.firstMatch(in: line, range: NSRange(line.startIndex..., in: line)) != nil
    }

    static func starts(_ lines: [String], at i: Int) -> Bool {
        guard i + 1 < lines.count, lines[i].contains("|"), lines[i + 1].contains("-"),
              !interrupts(lines[i]), !matches(opening, lines[i]) else { return false }
        let separators = cells(lines[i + 1])
        guard separators.count <= columnsMax, separators.allSatisfy(isSeparator) else { return false }
        return cells(lines[i]).count == separators.count
    }

    /// `---`, `:--`, `--:` or `:-:`, at least one dash (markdown.mjs `SEP_CELL`).
    private static func isSeparator(_ cell: String) -> Bool {
        var core = Substring(cell)
        if core.hasPrefix(":") { core = core.dropFirst() }
        if core.hasSuffix(":") { core = core.dropLast() }
        return !core.isEmpty && core.allSatisfy { $0 == "-" }
    }

    static func cells(_ row: String) -> [String] {
        var row = Substring(row.trimmingCharacters(in: .whitespaces))
        if row.hasPrefix("|") { row = row.dropFirst() }
        if row.hasSuffix("|"), !row.hasSuffix("\\|") { row = row.dropLast() }
        var result: [String] = [], part = "", ticks = 0
        var index = row.startIndex
        while index < row.endIndex {
            let ch = row[index]
            let next = row.index(after: index)
            if ch == "\\", next < row.endIndex, row[next] == "|" {
                part.append("|"); index = row.index(after: next); continue
            } else if ch == "`" {
                var count = 1, end = next
                while end < row.endIndex, row[end] == "`" { count += 1; end = row.index(after: end) }
                ticks = ticks == count ? 0 : (ticks == 0 ? count : ticks)
                part += String(repeating: "`", count: count); index = end; continue
            } else if ch == "|", ticks == 0 {
                result.append(part.trimmingCharacters(in: .whitespaces)); part = ""
            } else { part.append(ch) }
            index = next
        }
        result.append(part.trimmingCharacters(in: .whitespaces))
        return result
    }
}

struct MarkdownText: View {
    let text: String
    /// The face the agent's words are set in (Settings' Appearance).
    @AppStorage(Appearance.agentFontKey) private var agentFont = Appearance.AgentFont.standard
    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            ForEach(MarkdownBlock.parse(text)) { block in
                switch block.kind {
                case .code(let language):
                    VStack(alignment: .leading, spacing: 10) {
                        HStack {
                            Text(language.isEmpty ? "Code" : language).font(.caption).foregroundStyle(.secondary)
                            Spacer()
                            Button("Copy code", systemImage: "doc.on.doc") { UIPasteboard.general.string = block.text }
                                .labelStyle(.iconOnly).font(.caption).frame(minWidth: 44, minHeight: 32)
                        }
                        ScrollView(.horizontal) { Text(block.text).font(.callout.monospaced()).textSelection(.enabled) }
                    }
                    .padding(14).background(FragmentStyle.surface, in: RoundedRectangle(cornerRadius: 14))
                case .heading:
                    inline(block.text).font(agentFont.heading.weight(.semibold))
                case .quote:
                    HStack(alignment: .top, spacing: 12) {
                        RoundedRectangle(cornerRadius: 2).fill(.secondary.opacity(0.3)).frame(width: 3)
                        inline(block.text).foregroundStyle(.secondary)
                    }.fixedSize(horizontal: false, vertical: true)
                case .paragraph:
                    inline(block.text).font(agentFont.body).lineSpacing(5)
                case .table(let table):
                    TableView(table: table, cell: Self.spans)
                }
            }
        }
        .font(agentFont.body).fontDesign(agentFont.design)
        .frame(maxWidth: .infinity, alignment: .leading)
    }
    private func inline(_ source: String) -> some View {
        Self.spans(source).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
    }
    /// Its inline formatting and links.
    static func spans(_ source: String) -> Text { Text(MessageLinks.spans(source)) }
}

/// A table in a reply: its header in bold over its rows, lines between them, on
/// a surface of its own; wider than the reply, it scrolls sideways, each
/// column wrapping at a reading width. Digits line up in columns.
private struct TableView: View {
    let table: MarkdownTable
    let cell: (String) -> Text
    /// A column's widest, past which its cells wrap.
    @ScaledMetric(relativeTo: .callout) private var columnMax = 240

    var body: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            Grid(alignment: .leading, horizontalSpacing: 0, verticalSpacing: 0) {
                GridRow {
                    ForEach(Array(table.header.enumerated()), id: \.offset) { column, text in
                        item(text, column).font(.callout.weight(.semibold)).gridColumnAlignment(alignment(column))
                    }
                }
                // the header's line a little heavier than the rows'
                Rectangle().fill(Color.primary.opacity(0.18)).frame(height: 1)
                ForEach(Array(table.rows.enumerated()), id: \.offset) { index, row in
                    if index > 0 { Divider() }
                    GridRow {
                        ForEach(Array(row.enumerated()), id: \.offset) { column, text in item(text, column).font(.callout) }
                    }
                }
            }
            // round by its background and border alone: a clip on a table
            // thousands of points tall drew none of its reply (400 rows)
            .background(FragmentStyle.surface, in: RoundedRectangle(cornerRadius: 14))
            .overlay(RoundedRectangle(cornerRadius: 14).strokeBorder(Color.primary.opacity(0.1), lineWidth: 0.5))
        }
        .scrollBounceBehavior(.basedOnSize, axes: .horizontal)
        .textSelection(.enabled)
        .accessibilityIdentifier("markdownTable")
    }

    private func item(_ text: String, _ column: Int) -> some View {
        AtMost(width: columnMax) {
            cell(text).monospacedDigit()
                .multilineTextAlignment(textAlignment(column))
                .fixedSize(horizontal: false, vertical: true)
        }
        .frame(maxWidth: columnMax, alignment: Alignment(horizontal: alignment(column), vertical: .center))
        .padding(.horizontal, 14).padding(.vertical, 10)
    }
    private func alignment(_ column: Int) -> HorizontalAlignment {
        switch column < table.align.count ? table.align[column] : .leading {
        case .leading: .leading
        case .center: .center
        case .trailing: .trailing
        }
    }
    private func textAlignment(_ column: Int) -> TextAlignment {
        switch column < table.align.count ? table.align[column] : .leading {
        case .leading: .leading
        case .center: .center
        case .trailing: .trailing
        }
    }
}

/// Its one view offered at most `width`, however wide it's offered: a
/// horizontal scroll offers a table no width, and a cell measured so would
/// be one line tall, its row too short for the lines it wraps to at its
/// column's width (`frame(maxWidth:)` caps only what it reports).
private struct AtMost: Layout {
    let width: CGFloat
    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        subviews.first?.sizeThatFits(ProposedViewSize(width: min(proposal.width ?? width, width), height: nil)) ?? .zero
    }
    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        subviews.first?.place(at: bounds.origin, proposal: ProposedViewSize(width: bounds.width, height: bounds.height))
    }
}

/// The web addresses in a message's words, as the web's renderer links
/// them (cell/markdown.mjs): a Markdown link's target, an `<autolink>`, or
/// a bare http(s) URL, which ends before trailing punctuation. A tap opens
/// one (`ChatView`'s openURL: a fragment's page in the app, others in
/// Safari); a long press on its message copies or shares it.
enum MessageLinks {
    /// cell/markdown.mjs's bare URL, `https?://[^\s<>]*[^\s<>.,;:!?'")\]*_~]`.
    private static let bare = try! NSRegularExpression(pattern: #"https?://[^\s<>]*[^\s<>.,;:!?'")\]*_~]"#)
    private nonisolated(unsafe) static let nameAt = try! Regex("[a-z0-9](?:-?[a-z0-9])*--[a-km-np-z2-9]{4}")
    /// A message's links at most: past them, it names none more.
    static let max = 8

    /// The links a message shows, the very URLs its words link (a tap opens
    /// the same one a copy or share takes): a reply's Markdown parsed as
    /// `MarkdownText` draws it, code blocks aside; the person's own words
    /// as typed, bare URLs alone.
    static func find(in text: String, markdown: Bool) -> [URL] {
        let shown: [AttributedString] = markdown
            ? MarkdownBlock.parse(text).flatMap { block -> [AttributedString] in
                switch block.kind {
                case .code: []
                // a table's are its cells', each as `TableView` draws it
                case .table(let table): (table.header + table.rows.joined()).map(spans)
                default: [spans(block.text)]
                }
            }
            : [linked(AttributedString(text))]
        var found: [URL] = []
        for part in shown {
            for run in part.runs {
                guard let url = run.link, !found.contains(url) else { continue }
                found.append(url)
                if found.count == max { return found }
            }
        }
        return found
    }

    /// A reply's inline Markdown, its bare URLs linked too: as it's drawn.
    static func spans(_ source: String) -> AttributedString {
        linked((try? AttributedString(markdown: source, options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace))) ?? AttributedString(source))
    }

    /// `text` with its bare URLs linked too, every link underlined: links
    /// stand apart from words in the app's tint, which is the text's own.
    static func linked(_ text: AttributedString) -> AttributedString {
        var text = text
        let plain = String(text.characters)
        for match in bare.matches(in: plain, range: NSRange(plain.startIndex..., in: plain)) {
            guard let range = Range(match.range, in: plain), let url = URL(string: String(plain[range])) else { continue }
            let start = text.characters.index(text.startIndex, offsetBy: plain.distance(from: plain.startIndex, to: range.lowerBound))
            let end = text.characters.index(start, offsetBy: plain.distance(from: range.lowerBound, to: range.upperBound))
            if text[start..<end].runs.allSatisfy({ $0.link == nil }) { text[start..<end].link = url }
        }
        for run in text.runs where run.link != nil { text[run.range].underlineStyle = .single }
        return text
    }

    /// A page of a fragment of this deployment, as the web's `fragmentPage`
    /// (templates/chat/site/chat.js) tells one: its host a name (`NAME_AT`)
    /// then the deployment's own domain for fragments, on its scheme and
    /// port (`pages`); its name. Any other address is none, however alike.
    static func fragmentName(_ url: URL, pages: FragmentPages?) -> String? {
        guard let pages, url.scheme?.lowercased() == pages.scheme, url.user == nil, url.password == nil,
              url.port == pages.port, let host = url.host?.lowercased(), let dot = host.firstIndex(of: ".") else { return nil }
        let label = String(host[..<dot])
        return host[host.index(after: dot)...] == pages.domain && label.wholeMatch(of: nameAt) != nil ? label : nil
    }
}

/// Where this deployment serves fragments' pages: `<name>.<domain>` on a
/// scheme and port, as a fragment's own canonical URL says it
/// (`GET /api/f/{name}/status`, `urls.canonical`).
struct FragmentPages: Equatable, Sendable {
    let scheme: String
    let domain: String
    let port: Int?
    /// From a fragment's canonical URL, which must be its name's.
    init?(canonical: URL, name: String) {
        guard let scheme = canonical.scheme?.lowercased(), ["http", "https"].contains(scheme),
              let host = canonical.host?.lowercased(), host.hasPrefix(name + "."), host.count > name.count + 1 else { return nil }
        self.scheme = scheme
        self.domain = String(host.dropFirst(name.count + 1))
        self.port = canonical.port
    }
}
