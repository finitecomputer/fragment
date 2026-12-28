import SwiftUI

/// One thing the platform tells the person (`GET /api/notices`, FIN-458),
/// in the server's own words, with what they may do about it. Every kind is
/// drawn the same way (`NoticesBand`): nothing here reads `kind`, so a new
/// kind is the server's alone, as on the web (cell/shell/computer.js
/// `noticeRow`).
struct Notice: Decodable, Identifiable, Equatable, Sendable {
    /// When what it tells ends by the clock alone: shown as `said`, then
    /// how long until `at` (`untilSaid`), and gone once it passes.
    struct Until: Decodable, Equatable, Sendable {
        let at: Int64
        let said: String
    }
    /// A route to post `body` to with this iPhone's key, or a page to open.
    struct Action: Decodable, Equatable, Sendable {
        let label: String
        var post: String?
        var body: JSONValue?
        var open: String?
        /// A page of one of theirs to open here, as an answer's is
        /// (`Library.answered`): a wait's place (`Notice(wait:)`), never
        /// from the wire.
        var page: FragmentSummary? = nil
        private enum CodingKeys: String, CodingKey { case label, post, body, open }
    }
    let id: String
    let kind: String
    /// `warn`, or anything else (an older app's unknown level) drawn as `info`.
    let level: String
    let title: String
    var text: String?
    var detail: String?
    var until: Until?
    var actions: [Action]
    /// It must be answered: shown alone over the whole app
    /// (`MustAnswerView`), never in the band, until the read after an
    /// answer of it has it no more.
    var mustAnswer: Bool
    /// For a notifications inbox alone (a low-credit warning), never a
    /// banner's: the web's inbox lists it (cell/shell/notifications.js) and
    /// its band leaves it out (cell/shell/computer.js `renderComputer`).
    /// This app has no inbox, so it shows none (`NoticeItem.all`).
    var quiet: Bool

    var warns: Bool { level == "warn" }

    private enum Keys: String, CodingKey { case id, kind, level, title, text, detail, until, actions, mustAnswer, quiet }
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: Keys.self)
        id = try c.decode(String.self, forKey: .id)
        kind = try c.decode(String.self, forKey: .kind)
        level = try c.decode(String.self, forKey: .level)
        title = try c.decode(String.self, forKey: .title)
        text = try c.decodeIfPresent(String.self, forKey: .text)
        detail = try c.decodeIfPresent(String.self, forKey: .detail)
        until = try c.decodeIfPresent(Until.self, forKey: .until)
        actions = try c.decodeIfPresent([Action].self, forKey: .actions) ?? []
        mustAnswer = try c.decodeIfPresent(Bool.self, forKey: .mustAnswer) ?? false
        quiet = try c.decodeIfPresent(Bool.self, forKey: .quiet) ?? false
    }

    /// Whether it still tells something at `now` (ms): one whose time
    /// passed is gone, though no one told this iPhone yet.
    func shown(at now: Int64) -> Bool { until.map { $0.at > now } ?? true }

    /// A countdown in words at `now` (ms), as the web says it
    /// (cell/shell/computer.js `untilSaid`): whole minutes up; the last
    /// minute, under a minute.
    static func untilSaid(_ until: Until, now: Int64) -> String {
        let left = until.at - now
        guard left > 60_000 else { return "\(until.said) in under a minute." }
        let minutes = (left + 59_999) / 60_000
        guard minutes > 60 else { return "\(until.said) in \(minutes) min." }
        let (h, m) = (minutes / 60, minutes % 60)
        return "\(until.said) in \(h) h\(m > 0 ? " \(m) min" : "")."
    }
}

/// A wait on the person (docs/api.md, "Waiting on you"; the web's
/// cell/shell/waiting.js): a question a fragment of theirs asks them,
/// carried as a listed record on their list. Its row says whom it asks, a
/// title, a line and until when; its record, read once (`Offer`), says
/// where to look and what to answer. It is drawn as a notice is
/// (`Notice(wait:)`), atop them: its answers and Dismiss each post the
/// person's own answer naming it, which only whom it asks may make, and
/// the platform then lists it no more. Nothing here reads what it is about.
struct Wait: Equatable, Sendable {
    static let kind = "waiting"
    static let dismissed = "dismissed"
    // fragment_proto::waiting's, as the web copies them (xtask/src/guards.rs,
    // `the_shell_copies_its_limits`)
    static let actionsMax = 3
    static let labelMaxChars = 32
    static let openMaxBytes = 512
    let fragment: String
    let channel: String
    let seq: Int64
    let title: String
    var text: String?
    var until: Int64?
    let at: Int64
    var key: String { "\(fragment)\n\(channel)\n\(seq)" }

    /// The waits on `me` in `fragments` at `now` (ms), the newest first
    /// (waiting.js `waitsOn`): a `waiting` record with its seq, asking
    /// them, with a title, whose `until` (ms) has not passed.
    static func all(_ fragments: [FragmentSummary], me: String?, now: Int64) -> [Wait] {
        guard let me, !me.isEmpty else { return [] }
        func said(_ value: String?) -> String? { value.flatMap { $0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? nil : $0 } }
        var found: [Wait] = []
        for fragment in fragments {
            for record in fragment.listed ?? [] {
                guard record.kind == kind, let seq = record.seq, seq >= 1, said(record.fields?["asks"]) == me,
                      let title = said(record.fields?["title"]) else { continue }
                let until = said(record.fields?["until"]).flatMap { $0.utf8.count <= 16 && $0.utf8.allSatisfy { (48...57).contains($0) } ? Int64($0) : nil }
                if let until, until <= now { continue }
                found.append(Wait(fragment: fragment.name, channel: record.channel, seq: seq, title: title,
                                  text: said(record.fields?["text"]), until: until, at: record.at))
            }
        }
        return found.sorted { $0.at > $1.at }
    }

    /// What its record offers (fragment_proto::waiting::Waiting::read; the
    /// web's `offered`): at most three answers, each an op its channel's
    /// trigger runs, labelled; where in its fragment to look; and the `ref`
    /// its answer carries back.
    struct Offer: Equatable, Sendable {
        struct Answer: Equatable, Sendable { let label: String; let op: String }
        var answers: [Answer] = []
        var open = "/"
        var ref: String?
        /// Its channel no longer keeps its record (its retention): no record
        /// says whom it asks, so an answer to it is refused; Open alone.
        var gone = false

        /// A wait whose record is gone.
        static let gone: Offer = { var o = Offer(.null); o.gone = true; return o }()

        init(_ body: JSONValue) {
            for action in body["actions"].array {
                guard answers.count < Wait.actionsMax else { break }
                guard let label = action["label"].string, !label.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
                      let op = action["op"].string, Wait.isKind(op), op != Wait.dismissed else { continue }
                answers.append(Answer(label: String(label.prefix(Wait.labelMaxChars)), op: op))
            }
            if let open = body["open"].string, Wait.isPlace(open) { self.open = open }
            ref = body["ref"].string
        }
    }

    /// A listed kind (fragment_proto::valid_listed_kind): an answer's.
    static func isKind(_ kind: String) -> Bool {
        (1...64).contains(kind.utf8.count) && kind.utf8.allSatisfy { $0.isLetterOrDigit || $0 == 46 || $0 == 95 || $0 == 45 }
    }
    /// A place in its fragment's own site (fragment_proto::waiting::place).
    static func isPlace(_ path: String) -> Bool {
        let bytes = Array(path.utf8)
        guard bytes.first == 47, bytes.count <= openMaxBytes, bytes.count < 2 || (bytes[1] != 47 && bytes[1] != 92) else { return false }
        return !path.unicodeScalars.contains { $0.value < 0x20 || (0x7f...0x9f).contains($0.value) }
    }

    /// Its answer of `kind` (an answer's op, or `dismissed`), as the post
    /// that says it: its id the wait's, as the web's is
    /// (fragment_proto::waiting::answer_id), so either's again is the same post.
    func answer(_ kind: String, ref: String?) -> JSONValue {
        var body: [String: JSONValue] = ["kind": .string(kind), "answers": .object(["channel": .string(channel), "seq": .number(Double(seq))])]
        if let ref { body["ref"] = .string(ref) }
        return .object(["id": .string("wait:\(channel):\(seq)"), "body": .object(body)])
    }
}

private extension UInt8 {
    var isLetterOrDigit: Bool { (48...57).contains(self) || (65...90).contains(self) || (97...122).contains(self) }
}

extension Notice {
    /// `wait` as a notice, so it is drawn as every notice is: its title and
    /// line, the app it is in, its answers, Open (where it says to look,
    /// `page`: its fragment, at its place once `pages` is known) and Dismiss.
    init(wait: Wait, offer: Wait.Offer, in fragment: FragmentSummary?, pages: FragmentPages?) {
        let post = "/api/f/\(wait.fragment)/channels/\(wait.channel)"
        var page = fragment
        if let pages, page?.kind != "chat" {
            page?.link = URL(string: "\(pages.scheme)://\(wait.fragment).\(pages.domain)\(pages.port.map { ":\($0)" } ?? "")\(offer.open)")
        }
        id = "wait:\(wait.fragment):\(wait.channel):\(wait.seq)"
        kind = Wait.kind
        level = "info"
        title = wait.title
        text = wait.text
        detail = "In \(fragment?.displayTitle ?? wait.fragment)"
        until = nil
        let open = page.map { [Action(label: "Open", page: $0)] } ?? []
        actions = offer.gone ? open
            : offer.answers.map { Action(label: $0.label, post: post, body: wait.answer($0.op, ref: offer.ref)) }
                + open + [Action(label: "Dismiss", post: post, body: wait.answer(Wait.dismissed, ref: offer.ref))]
        mustAnswer = false
        quiet = false
    }
}

/// An action of a notice that failed (`Library.act`): why, in the server's
/// words for its refusal (`refused`) or the app's for a call that never
/// reached it, and its notice's title and level, so a refusal can be said
/// after its notice is gone.
struct NoticeFailure: Equatable, Sendable {
    let said: String
    let refused: Bool
    let title: String
    let warns: Bool
}

/// What the person is told, over every page: each notice as the server
/// said it, the most pressing first, and a line when the last read of them
/// failed (what it said before stays under it, with Try again).
///
/// One is one line, its title and its main action; a tap opens its words.
/// Several stack as iOS stacks notifications, the first with the edges of
/// the rest behind it, and a tap fans them out full screen, as Notification
/// Center does (`NoticesFan`, over the whole app): each card flies from
/// its place in the stack to its place in the list, and the X folds them back.
struct NoticesBand: View {
    let library: Library
    let api: FragmentAPI
    /// The most of the page it takes (`FragmentRoot`'s share of its
    /// height): past it, it scrolls, so the page and its toolbar stay.
    let maxHeight: CGFloat
    /// All of them, fanned out full screen (`NoticesFan`).
    @Binding var fanned: Bool
    /// Where each card is in the stack, for the fan to fly from.
    let space: Namespace.ID
    @State private var height: CGFloat = 0
    /// The one notice whose words are open, alone in the band.
    @State private var opened = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        // a countdown says its minutes live, and a notice whose time passed goes
        TimelineView(.periodic(from: .now, by: 15)) { context in
            let now = Int64(context.date.timeIntervalSince1970 * 1000)
            let items = NoticeItem.all(library, now: now)
            if let first = items.first {
                ScrollView {
                    Group {
                        if items.count == 1 {
                            NoticeItemView(item: first, library: library, api: api, now: now, open: opened) {
                                withAnimation(reduceMotion ? nil : .snappy(duration: 0.25)) { opened.toggle() }
                            }
                        } else {
                            // fanned: its place kept, empty (and unread), while the cards are in the fan
                            stacked(items, now: now).opacity(fanned ? 0 : 1).accessibilityHidden(fanned)
                        }
                    }
                    // nothing below: the toolbar's own margin is the gap above its buttons
                    .padding(.horizontal, 12).padding(.top, 6)
                    .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { height = $0 }
                }
                .scrollBounceBehavior(.basedOnSize)
                // no shade of its own at its edges: the page shows through as it is
                .scrollEdgeEffectHidden(true, for: .all)
                // The glass's shadow falls past the band unless its notices
                // overflow it; overflowing, they never scroll under the toolbar,
                // however it was scrolled when a notice went.
                .scrollClipDisabled(height <= maxHeight)
                .frame(height: min(height, maxHeight))
                .clipShape(Rectangle().inset(by: height > maxHeight ? 0 : -32))
            }
        }
        .sensoryFeedback(.selection, trigger: opened)
        .sensoryFeedback(.impact(weight: .light), trigger: fanned)
    }

    private func fan() {
        // no typing on the fan: the keyboard goes (Home's own waits, covered, until it folds)
        UIApplication.shared.sendAction(#selector(UIResponder.resignFirstResponder), to: nil, from: nil, for: nil)
        withAnimation(reduceMotion ? nil : .spring(duration: 0.45, bounce: 0.15)) { fanned = true }
    }

    /// The first, with up to two glass edges of the rest beneath it, each
    /// the place its card flies from as they fan out (the rest come from the
    /// last edge); a tap anywhere but its button fans them out.
    private func stacked(_ items: [NoticeItem], now: Int64) -> some View {
        let edges = min(items.count - 1, 2)
        return NoticeItemView(item: items[0], library: library, api: api, now: now, open: false, tap: fan)
            .stackPlace(items[0].id, in: space, held: !fanned)
            .background(alignment: .bottom) {
                ZStack(alignment: .bottom) {
                    ForEach((1...edges).reversed(), id: \.self) { depth in
                        ZStack {
                            // its card's place, and under the last edge the rest's: as
                            // wide as the cards, so a card keeps its width (and its
                            // words their lines) as it flies, and only its height grows
                            Color.clear.stackPlace(items[depth].id, in: space, held: !fanned)
                            if depth == edges {
                                ForEach(items.dropFirst(edges + 1)) { item in
                                    Color.clear.stackPlace(item.id, in: space, held: !fanned)
                                }
                            }
                            Color.clear
                                .glassEffect(.regular, in: RoundedRectangle(cornerRadius: 20, style: .continuous))
                                .shadow(color: .black.opacity(0.08), radius: 3, y: 1)
                                .padding(.horizontal, CGFloat(depth) * 12)
                        }
                        .frame(height: 36)
                        // each 8 points lower than the one before: laid out
                        // where it shows (not an offset), so a card flies from here
                        .alignmentGuide(.bottom) { $0[.bottom] + CGFloat(edges - depth) * 8 }
                    }
                }
                .alignmentGuide(.bottom) { $0[.bottom] - CGFloat(edges) * 8 }
            }
            .padding(.bottom, CGFloat(edges) * 8)
            .contentShape(Rectangle())
            .onTapGesture(perform: fan)
            .accessibilityAction(named: "Show all \(items.count)", fan)
            .accessibilityIdentifier("noticesStack")
    }
}

private extension View {
    /// A card's place in the stack, while the stack `held` it: fanned out,
    /// the stack lets go, so the fan's cards fly from here rather than
    /// the stack's following them (and back, as the fan goes).
    @ViewBuilder func stackPlace(_ id: String, in space: Namespace.ID, held: Bool) -> some View {
        if held { matchedGeometryEffect(id: id, in: space, anchor: .top) } else { self }
    }
}

/// A notice's full-size button pressed: dimmed and a little smaller, as
/// iOS's own are, never its colour changed.
private struct NoticePress: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .opacity(configuration.isPressed ? 0.7 : 1)
            .scaleEffect(configuration.isPressed ? 0.97 : 1)
            .animation(.easeOut(duration: 0.15), value: configuration.isPressed)
    }
}

/// Every notice fanned out over the whole app, as Notification Center shows
/// them: each with all its words and actions, scrolling. From Home's band
/// each card grows from its place in the stack (`NoticesBand`), never faded;
/// from Settings' bell they fade in. The wallpaper beneath
/// (`NoticesFanBackdrop`) and the title and X above (`NoticesFanHeader`)
/// fade in and out around them. The X folds them back; so does the last
/// one's going.
struct NoticesFan: View {
    let library: Library
    let api: FragmentAPI
    let space: Namespace.ID
    let close: () -> Void
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        TimelineView(.periodic(from: .now, by: 15)) { context in
            let now = Int64(context.date.timeIntervalSince1970 * 1000)
            let items = NoticeItem.all(library, now: now)
            ScrollView {
                VStack(spacing: 10) {
                    ForEach(Array(items.enumerated()), id: \.element.id) { index, item in
                        NoticeItemView(item: item, library: library, api: api, now: now, open: true, full: true) {}
                            // top to top with its place in the stack: it unfolds down from there
                            .matchedGeometryEffect(id: item.id, in: space, anchor: .top)
                            // each over the ones below it, as the stack has them: they slide out from under
                            .zIndex(Double(items.count - index))
                    }
                }
                .padding(.horizontal, 12).padding(.bottom, 24)
            }
            .scrollClipDisabled()
            // under the header's title and X
            .contentMargins(.top, NoticesFanHeader.height, for: .scrollContent)
            .onChange(of: items.count) { _, count in
                // none left: it folds; one stays, "1 Notice" (Settings' bell opens even one)
                if count == 0 { withAnimation(reduceMotion ? nil : NoticesFanHeader.folding, close) }
            }
        }
        // Not `.isModal`: VoiceOver skips a modal element's siblings, and the
        // header with its X is one, so Close was out of reach. The page under
        // the fan is hidden from VoiceOver already (`FragmentRoot`); the
        // escape gesture folds the fan too, as it closes a sheet.
        .accessibilityAction(.escape) { withAnimation(reduceMotion ? nil : NoticesFanHeader.folding, close) }
    }
}

/// The wallpaper under the fanned notices, as Home's glass sits on it.
struct NoticesFanBackdrop: View {
    var body: some View { DesktopWallpaper().ignoresSafeArea() }
}

/// The fan's title, how many there are ("3 Notices"), and its X, over its
/// cards; the X folds them back into the stack.
struct NoticesFanHeader: View {
    static let height: CGFloat = 64
    static let folding = Animation.spring(duration: 0.4, bounce: 0.1)
    let library: Library
    let close: () -> Void
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    static func title(_ count: Int) -> String { count == 1 ? "1 Notice" : "\(count) Notices" }

    var body: some View {
        HStack {
            // a notice whose time passes goes from the count as from the list
            TimelineView(.periodic(from: .now, by: 15)) { context in
                Text(Self.title(NoticeItem.all(library, now: Int64(context.date.timeIntervalSince1970 * 1000)).count))
                    .font(.largeTitle).contentTransition(.numericText()).animation(.snappy, value: library.notices.count)
            }
            Spacer()
            Button { withAnimation(reduceMotion ? nil : Self.folding, close) } label: {
                Image(systemName: "xmark").font(.system(size: 17, weight: .semibold)).frame(width: 32, height: 32)
            }
            .buttonStyle(.glass).buttonBorderShape(.circle)
            .accessibilityLabel("Close").accessibilityIdentifier("noticesClose")
        }
        .padding(.horizontal, 20).padding(.top, 8)
        .frame(maxHeight: .infinity, alignment: .top)
    }
}

extension Library {
    /// How many things the band tells at `now` (ms): its notices, a failed
    /// read, refusals (`NoticeItem.all`).
    func noticeCount(at now: Int64) -> Int { NoticeItem.all(self, now: now).count }
}

/// One thing the band tells: a failed read, a notice, or the refusal of an
/// answer whose notice is gone. A quiet notice is none of them: it is an
/// inbox's, and this app has none (`Notice.quiet`).
private enum NoticeItem: Identifiable {
    case refresh, notice(Notice), refusal(String, NoticeFailure)
    var id: String {
        switch self { case .refresh: "refresh"; case .notice(let notice): "notice:" + notice.id; case .refusal(let id, _): "refused:" + id }
    }
    @MainActor static func all(_ library: Library, now: Int64) -> [NoticeItem] {
        (library.noticesFailed ? [.refresh] : [])
            + library.waitNotices(at: now).map(NoticeItem.notice)
            + library.notices.filter { $0.shown(at: now) && !$0.mustAnswer && !$0.quiet }.map(NoticeItem.notice)
            + library.refusals(at: now).map { .refusal($0.id, $0.failure) }
    }
}

/// An item's card. In the band, a notice is one line with its main action,
/// its words once `open`; `full` (the full screen), all its words and every
/// action under them.
private struct NoticeItemView: View {
    let item: NoticeItem
    let library: Library
    let api: FragmentAPI
    let now: Int64
    let open: Bool
    var full = false
    /// The card's tap (anywhere but a button).
    let tap: () -> Void
    @Environment(\.openURL) private var openURL
    /// At the accessibility text sizes a label on one line beside the title
    /// outgrows the screen (it pushed the page's own toolbar off it): there
    /// the main action goes under the title, actions stack, and labels wrap.
    @Environment(\.dynamicTypeSize) private var typeSize
    private var roomy: Bool { !typeSize.isAccessibilitySize }

    var body: some View {
        switch item {
        case .refresh:
            card { NoticesRefresh(library: library, api: api) }.accessibilityIdentifier("noticesRefresh")
        case .notice(let notice): row(notice)
        case .refusal(let id, let failure): refused(id, failure)
        }
    }

    /// A refusal whose notice is gone: its title and the server's words,
    /// until OK (which asks nothing).
    private func refused(_ id: String, _ failure: NoticeFailure) -> some View {
        card {
            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 10) {
                    Image(systemName: "exclamationmark.circle.fill").font(.system(size: 18)).foregroundStyle(.red)
                    Text(failure.title).font(.subheadline.weight(.semibold)).lineLimit(full ? nil : 2)
                    Spacer(minLength: 4)
                    Button { library.failedNotices[id] = nil } label: { Text("OK").foregroundStyle(Color(.systemBackground)) }
                        .buttonStyle(.borderedProminent).buttonBorderShape(.capsule).controlSize(.small)
                }
                Text(failure.said).font(.footnote).foregroundStyle(.secondary).padding(.leading, 28)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .contentShape(Rectangle()).onTapGesture(perform: tap)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("refused:\(id)")
    }

    private func row(_ notice: Notice) -> some View {
        let failure = library.failedNotices[notice.id]
        // A question with no further detail shows both answers together.
        let details = notice.text != nil || notice.until != nil || notice.detail != nil
        let together = full || (!details && notice.actions.count == 2)
        let open = open || together || failure != nil
        return card {
            VStack(alignment: .leading, spacing: 8) {
                HStack(spacing: 10) {
                    Image(systemName: notice.warns ? "exclamationmark.circle.fill" : "info.circle.fill")
                        .font(.system(size: 18)).foregroundStyle(notice.warns ? Color.red : Color.secondary)
                    Text(notice.title).font(.subheadline.weight(.semibold)).lineLimit(open ? nil : 2)
                    if !together && (details || notice.actions.count > 1) {
                        Image(systemName: "chevron.down").font(.caption.weight(.semibold)).foregroundStyle(.tertiary)
                            .rotationEffect(.degrees(open ? 180 : 0))
                    }
                    Spacer(minLength: 4)
                    if !together && roomy, let main = notice.actions.first { button(notice, main, main: true) }
                }
                if !together && !roomy, let main = notice.actions.first { button(notice, main, main: true).padding(.leading, 28) }
                if open {
                    // every word it says, however little room the page leaves (the keyboard up)
                    VStack(alignment: .leading, spacing: 2) {
                        if let text = notice.text { Text(text).font(.footnote).foregroundStyle(.secondary) }
                        if let until = notice.until { Text(Notice.untilSaid(until, now: now)).font(.footnote).foregroundStyle(.secondary) }
                        if let failure { Text(failure.said).font(.footnote).foregroundStyle(.secondary) }
                        if let detail = notice.detail { Text(detail).font(.caption2).foregroundStyle(.tertiary).padding(.top, 2) }
                    }
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.leading, 28)
                    // the full screen: every action under its words, full size and
                    // sharing the card's width; the band: the rest, small
                    let shown = together ? notice.actions : Array(notice.actions.dropFirst())
                    if !shown.isEmpty {
                        let row = roomy ? AnyLayout(HStackLayout(spacing: full ? 12 : 8)) : AnyLayout(VStackLayout(alignment: .leading, spacing: 8))
                        row {
                            ForEach(Array(shown.enumerated()), id: \.offset) { index, action in
                                button(notice, action, main: together && index == 0, wide: full)
                            }
                        }
                        .padding(.leading, full ? 0 : 28).padding(.top, full ? 4 : 0)
                    }
                }
            }
            .contentShape(Rectangle())
            .onTapGesture { if !together && (details || notice.actions.count > 1 || !open) { tap() } }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("notice:\(notice.id)")
    }

    /// `wide`: full size, as wide as it is given (the full screen's).
    @ViewBuilder private func button(_ notice: Notice, _ action: Notice.Action, main: Bool, wide: Bool = false) -> some View {
        let pressed = library.acting.contains(notice.id)
        let tap = {
            if let page = action.page { library.answered = page }
            else if let open = action.open, let url = URL(string: open) { openURL(url) }
            else { Task { if let outside = await library.act(notice, action, api: api) { openURL(outside) } } }
        }
        if wide {
            // the full screen's: a plain glass pill with a fine rim, the main one tinted.
            // Pressed, it dims and gives a little, as iOS's buttons do (interactive
            // glass lit a light pill dark, its words lost in dark mode)
            Button(action: tap) {
                Text(action.label).font(.subheadline.weight(.semibold)).lineLimit(roomy ? 1 : nil).multilineTextAlignment(.center)
                    .foregroundStyle(main ? Color(.systemBackground) : Color.primary)
                    .padding(.vertical, roomy ? 0 : 10)
                    .frame(maxWidth: .infinity).frame(minHeight: 44, maxHeight: roomy ? 44 : nil)
                    .background {
                        Capsule().strokeBorder(LinearGradient(colors: [.white.opacity(0.6), .white.opacity(0.05), .white.opacity(0.35)],
                                                              startPoint: .top, endPoint: .bottom), lineWidth: 0.75)
                    }
                    .glassEffect(.regular.tint(main ? Color(.label).opacity(0.9) : .clear), in: .capsule)
                    .contentShape(.capsule)
            }
            .buttonStyle(NoticePress()).disabled(pressed).opacity(pressed ? 0.6 : 1)
        } else if main {
            // its words in the page's own colour, on the app's primary tint (dark: white on white otherwise);
            // on one line: the title gives way first
            Button(action: tap) { label(action.label, wide: wide).foregroundStyle(Color(.systemBackground)) }
                .buttonStyle(.borderedProminent).buttonBorderShape(.capsule).controlSize(wide ? .large : .small).disabled(pressed)
        } else {
            Button(action: tap) { label(action.label, wide: wide) }
                .buttonStyle(.bordered).buttonBorderShape(.capsule).controlSize(wide ? .large : .small).disabled(pressed)
        }
    }
    @ViewBuilder private func label(_ text: String, wide: Bool) -> some View {
        if wide { Text(text).lineLimit(1).frame(maxWidth: .infinity) }
        else if roomy { Text(text).lineLimit(1).fixedSize() }
        else { Text(text).fixedSize(horizontal: false, vertical: true) }
    }

    private func card(@ViewBuilder _ content: () -> some View) -> some View {
        let shape = RoundedRectangle(cornerRadius: 22, style: .continuous)
        // full: as tall as it's given while it flies (its own height at rest,
        // in the fan's scroll), its words from the top, cut at its edge
        return content()
            .frame(maxWidth: .infinity, maxHeight: full ? .infinity : nil, alignment: .topLeading)
            .padding(full ? 14 : 12)
            // an iOS banner's glass and corners
            .glassEffect(.regular, in: shape)
            // full: it grows in sharp from the stack, not materializing (a blur)
            .glassEffectTransition(full ? .identity : .materialize)
            .clipShape(shape.inset(by: full ? 0 : -40))
    }
}

/// The line a failed read of the notices leaves (`Library.noticesFailed`):
/// what the last read said stays, and Try again reads again, posting no
/// answer. The band's, and the cover's too, as the band can't be reached
/// under it.
struct NoticesRefresh: View {
    let library: Library
    let api: FragmentAPI

    var body: some View {
        HStack {
            Text("Couldn't refresh your computer").font(.subheadline.weight(.semibold))
            Spacer()
            Button { Task { await library.load(api) } } label: { Text("Try again").foregroundStyle(Color(.systemBackground)) }
                .buttonStyle(.borderedProminent).buttonBorderShape(.capsule).controlSize(.small)
        }
    }
}

/// A notice that must be answered (`mustAnswer`), alone over the whole app
/// (`FragmentRoot`'s full-screen cover), as the web's (cell/shell/
/// computer.js `drawAsked`): its words, why its last answer failed, and
/// its answers, the first the main one, until the read after one of them
/// has it no more (`Library.asked`). It has no other way out. A read that
/// failed says so over it, with Try again (`NoticesRefresh`).
struct MustAnswerView: View {
    let library: Library
    let api: FragmentAPI
    let notice: Notice
    @Environment(\.openURL) private var openURL

    var body: some View {
        GeometryReader { page in
            ScrollView {
                VStack(alignment: .leading, spacing: 24) {
                    if library.noticesFailed { NoticesRefresh(library: library, api: api).accessibilityIdentifier("mustAnswerRefresh") }
                    VStack(alignment: .leading, spacing: 8) {
                        Text(notice.title).font(.title2.weight(.semibold))
                        if let text = notice.text { Text(text).foregroundStyle(.secondary) }
                        if let why = library.failedNotices[notice.id] { Text(why.said).foregroundStyle(.secondary) }
                        if let detail = notice.detail { Text(detail).font(.caption).foregroundStyle(.tertiary) }
                    }
                    .fixedSize(horizontal: false, vertical: true)
                    VStack(spacing: 10) {
                        ForEach(Array(notice.actions.enumerated()), id: \.offset) { index, action in
                            answer(action, main: index == 0)
                        }
                    }
                }
                .frame(maxWidth: 440, alignment: .leading)
                .padding(24)
                .frame(maxWidth: .infinity, minHeight: page.size.height)
            }
            .scrollBounceBehavior(.basedOnSize)
        }
        .background(FragmentStyle.background.ignoresSafeArea())
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("mustAnswer:\(notice.id)")
    }

    @ViewBuilder private func answer(_ action: Notice.Action, main: Bool) -> some View {
        let pressed = library.acting.contains(notice.id)
        let tap = {
            if let open = action.open, let url = URL(string: open) { openURL(url) }
            else { Task { if let outside = await library.act(notice, action, api: api) { openURL(outside) } } }
        }
        if main {
            Button(action: tap) { Text(action.label).foregroundStyle(Color(.systemBackground)).frame(maxWidth: .infinity) }
                .buttonStyle(.borderedProminent).buttonBorderShape(.capsule).controlSize(.large).disabled(pressed)
        } else {
            Button(action: tap) { Text(action.label).frame(maxWidth: .infinity) }
                .buttonStyle(.bordered).buttonBorderShape(.capsule).controlSize(.large).disabled(pressed)
        }
    }
}

/// Settings' Notices with none: a quiet page on Home's landscape, a meadow
/// at its foot swaying in a slow breeze, that parts where it's touched.
struct NoticesEmpty: View {
    static let meadow: CGFloat = 240
    var body: some View {
        VStack(spacing: 6) {
            Text("Nothing to see right now").font(.title3.weight(.semibold))
            // darker than secondary: clouds pass behind it
            Text("Go touch some grass.").foregroundStyle(.primary.opacity(0.72))
        }
        .multilineTextAlignment(.center)
        // centered in the sky above the grass
        .frame(maxWidth: .infinity, maxHeight: .infinity).padding(.bottom, Self.meadow)
        // down to the screen's very edge, under the home indicator
        .background(alignment: .bottom) {
            ZStack(alignment: .bottom) {
                DesktopWallpaper()
                Meadow().frame(height: Self.meadow)
            }.ignoresSafeArea()
        }
        .navigationTitle("Notices")
        .accessibilityIdentifier("noticesEmpty")
    }
}

/// Grass in three rows, back to front, each blade a curve whose tip a slow
/// wave of wind moves; a finger parts the blades around it, and they spring
/// back as it lifts, with a tap as it lands and a soft tick for each few
/// blades it brushes. Still with Reduce Motion, though a touch still parts them.
/// At 30 frames a second in the breeze and 60 under a finger: a breeze
/// needs no more, and the page costs little left open.
private struct Meadow: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.colorScheme) private var scheme
    /// Where the finger is, or was last; and when it went down and lifted.
    @State private var point = CGPoint(x: -1000, y: 0)
    @State private var pressed: Date?
    @State private var lifted = Date.distantPast
    /// Springing back once lifted, for the two seconds it takes.
    @State private var springing = false
    @State private var touches = 0
    /// Each few blades the finger brushes past, and where it last ticked.
    @State private var rustles = 0
    @State private var ticked: CGFloat = 0

    var body: some View {
        TimelineView(.animation(minimumInterval: moving ? 1 / 60 : 1 / 30, paused: reduceMotion)) { context in
            let now = reduceMotion ? Date() : context.date
            let push = strength(now)
            let t = reduceMotion ? 0 : context.date.timeIntervalSinceReferenceDate
            Canvas { canvas, size in
                Self.draw(in: &canvas, size: size, time: t, point: point, push: push, dark: scheme == .dark)
            }
        }
        .contentShape(Rectangle())
        .gesture(DragGesture(minimumDistance: 0)
            .onChanged { drag in
                if pressed == nil { pressed = .now; touches += 1; ticked = drag.location.x }
                if abs(drag.location.x - ticked) > 14 { rustles += 1; ticked = drag.location.x }
                point = drag.location
            }
            .onEnded { _ in pressed = nil; lifted = .now; springing = true })
        // settled: back to the breeze's rate
        .task(id: lifted) {
            try? await Task.sleep(for: .seconds(2))
            if !Task.isCancelled { springing = false }
        }
        .sensoryFeedback(.impact(flexibility: .soft, intensity: 0.9), trigger: touches)
        .sensoryFeedback(.impact(flexibility: .soft, intensity: 0.45), trigger: rustles)
        .accessibilityHidden(true)
    }

    /// Under a finger, or springing back from one.
    private var moving: Bool { pressed != nil || springing }

    /// How far the blades part, 0 to 1: easing in under the finger, then
    /// springing back past upright and settling once it lifts.
    private func strength(_ now: Date) -> Double {
        if let pressed { return reduceMotion ? 1 : min(1, now.timeIntervalSince(pressed) / 0.18) }
        if reduceMotion { return 0 }
        let gone = now.timeIntervalSince(lifted)
        return gone > 2 ? 0 : exp(-4.5 * gone) * cos(9 * gone)
    }

    /// The same every draw for blade `i` and trait `k`, in 0..<1.
    private static func seeded(_ i: Int, _ k: Int) -> Double {
        let x = sin(Double(i * 127 + k * 311) * 12.9898) * 43758.5453
        return x - x.rounded(.down)
    }

    private static func draw(in canvas: inout GraphicsContext, size: CGSize, time t: Double, point: CGPoint, push: Double, dark: Bool) {
        // back to front: shorter and paler behind, taller and deeper in front
        let rows: [(tall: ClosedRange<Double>, light: (Double, Double, Double), night: (Double, Double, Double))] = [
            (0.35...0.6, (0.66, 0.79, 0.56), (0.17, 0.25, 0.17)),
            (0.45...0.78, (0.48, 0.68, 0.40), (0.21, 0.33, 0.21)),
            (0.5...0.92, (0.32, 0.56, 0.30), (0.27, 0.42, 0.26)),
        ]
        let gap = 4.0
        let count = Int(size.width / gap) + 2
        for (row, look) in rows.enumerated() {
            let (r, g, b) = dark ? look.night : look.light
            // a row's blades in three shades, each one path: nine fills a
            // frame, not one a blade
            var shades = [Path(), Path(), Path()]
            for i in 0..<count {
                let id = row * 1000 + i
                let x = (Double(i) - 0.5 + seeded(id, 1)) * gap
                let height = size.height * (look.tall.lowerBound + seeded(id, 2) * (look.tall.upperBound - look.tall.lowerBound))
                let width = 3 + seeded(id, 3) * 3
                // the wind, a wave crossing from left to right, and each blade's own flutter
                let wind = sin(t * 0.8 - x * 0.012 + Double(row)) * 0.7 + sin(t * 1.9 + seeded(id, 4) * 6) * 0.3
                var lean = wind * height * 0.1
                // parted: away from the finger, most at it, none 80pt off
                let off = x - point.x
                let near = max(0, 1 - abs(off) / 80)
                lean += (off < 0 ? -1 : 1) * near * near * height * 0.5 * push
                let tip = CGPoint(x: x + lean, y: size.height - height * (1 - 0.15 * min(1, abs(lean) / height)))
                let bendY = size.height - height * 0.55
                let shade = Int(seeded(id, 5) * 3)
                shades[shade].move(to: CGPoint(x: x - width / 2, y: size.height))
                shades[shade].addQuadCurve(to: tip, control: CGPoint(x: x - width / 4 + lean * 0.3, y: bendY))
                shades[shade].addQuadCurve(to: CGPoint(x: x + width / 2, y: size.height), control: CGPoint(x: x + width / 4 + lean * 0.3, y: bendY))
                shades[shade].closeSubpath()
            }
            for (index, blades) in shades.enumerated() {
                let shade = 0.88 + Double(index) * 0.12
                canvas.fill(blades, with: .color(Color(red: r * shade, green: g * shade, blue: b * shade)))
            }
        }
    }
}
