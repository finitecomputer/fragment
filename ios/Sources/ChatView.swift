import PhotosUI
import SwiftUI
import UniformTypeIdentifiers

struct ChatView: View {
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var session: ChatSession
    @State private var followsBottom = true
    @State private var scrollingByHand = false
    /// A jump to the latest under way: scrolling is held off for it, which
    /// stops a fling's momentum. Momentum ran on past a jump made while it
    /// lasted, so the tap only hid the button.
    @State private var jumping = false
    /// The row the chat keeps in place as pages come in above it, while it
    /// is read back from its newest (`heldRow`).
    @State private var anchor: String?
    /// The composer has the keyboard: given it as a chat just made opens.
    @State private var composerFocused = false
    /// Messages heard (`ChatSession.heard`) when it last left the newest.
    @State private var heardAtLeave = 0
    /// The composer's top on screen: a message rises from where it was
    /// typed (`FlyingMessage`), the keyboard going or not.
    @State private var composerTop: CGFloat = 0
    /// A message just sent from the empty chat: its hello goes at once,
    /// not carried down with the keyboard first.
    @State private var leaving = false
    /// A message just sent, on its way to its place. Its rows wait unseen
    /// until it lands, and what its agent says of it (working, its draft)
    /// shows once it's there, not under it.
    @State private var flight: MessageFlight?
    let library: Library
    /// Opens a fragment of the person's (a chat, or an app at a page).
    let open: (FragmentSummary) -> Void

    init(session: ChatSession, library: Library, open: @escaping (FragmentSummary) -> Void) {
        _session = State(initialValue: session)
        self.library = library
        self.open = open
    }

    /// The timeline's scroll position, by row: `anchor` while the chat is
    /// read back from its newest; following it, none, and what SwiftUI says
    /// is on top then is let go, so nothing it writes as the follow scrolls
    /// redraws the chat.
    private var heldRow: Binding<String?> {
        Binding(get: { followsBottom ? nil : anchor }, set: { row in if !followsBottom { anchor = row } })
    }

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView {
              // At least as tall as what shows of it, from the top: a short
              // chat sits at the top however it opens (under Home's keyboard,
              // as its first message is sent), never placed at the foot and
              // left there as the keyboard goes, then snapped up. The height
              // is the layout's own, every pass (a spacer the scroll view's
              // visible size), never a measurement that can go stale.
              ZStack(alignment: .top) {
                Color.clear.containerRelativeFrame(.vertical)
                // Each part observes what it draws alone: a draft's next words
                // redraw the draft, a new record the rows (each an equatable
                // `ChatRow`, drawn again only when it changes), and the
                // stack draws only the rows on screen.
                LazyVStack(alignment: .leading, spacing: 24) {
                    // the top reached: the page before it (FIN-415's sentinel)
                    Color.clear.frame(height: 1)
                        // (again once a page is in, if the top is still in view)
                        .task(id: "\(session.oldestMessage ?? "")|\(session.paging)") { if session.read && !session.paging { session.page(.older) } }
                    ChatRows(session: session, library: library, open: open, flying: flight?.text)
                    PendingRows(session: session, flying: flight?.text)
                    WorkingLine(session: session, library: library)
                        .opacity(flight == nil ? 1 : 0).animation(.easeIn(duration: 0.25), value: flight == nil)
                    // the end of a window paged back reached: the page after it
                    Color.clear.frame(height: 1).id("bottom")
                        .task(id: "\(session.rows.last?.id ?? "")|\(session.paging)") { if session.detached && !session.paging { session.page(.newer) } }
                }
                .scrollTargetLayout()
                .frame(maxWidth: 660, alignment: .leading)
                .padding(.horizontal, 20).padding(.vertical, 24).frame(maxWidth: .infinity)
                // its backlog is laid out unseen, and shown once read, at its end
                .opacity(session.read ? 1 : 0)
              }
            }
            // Rows read in above keep the one shown in place, while the chat
            // is read back from its newest. Following the newest, no row is
            // held (`heldRow`): the follow below keeps the end in view, and a
            // row held as well fought it. In a short chat the lazy stack then
            // guessed its height two ways in turn and each rise was followed
            // again, all in one render, until iOS's watchdog ended the app
            // (FIN-419); and the row, held by its top center, moved the
            // timeline 20 points sideways.
            .scrollPosition(id: heldRow, anchor: .top)
            .scrollDismissesKeyboard(.interactively)
            .accessibilityIdentifier("timeline")
            .defaultScrollAnchor(.bottom, for: .initialOffset)
            .defaultScrollAnchor(.top, for: .alignment)
            // the top bar's glass gradient, never a hard edge and line
            .scrollEdgeEffectStyle(.soft, for: .top)
            .onScrollGeometryChange(for: Bool.self) { geometry in
                geometry.contentSize.height - geometry.visibleRect.maxY < 100
            } action: { _, nearBottom in
                if scrollingByHand && !jumping { followsBottom = nearBottom }
            }
            // Following the latest, the bottom stays pinned as the content
            // grows: rows the lazy stack drew taller than its guess (a reveal
            // landed short of the newest messages), a reply streaming in.
            .onScrollGeometryChange(for: CGFloat.self) { geometry in
                geometry.contentSize.height
            } action: { old, new in
                guard followsBottom, !scrollingByHand, !jumping, session.read,
                      !session.detached, !session.paging, new > old else { return }
                // Follow measured growth, not each token. Only the scroll
                // offset animates; initial positioning and Latest stay instant.
                let motion: Animation? = !reduceMotion && !session.drafts.isEmpty
                    ? .easeOut(duration: 0.16) : nil
                withAnimation(motion) { proxy.scrollTo("bottom", anchor: .bottom) }
            }
            .onScrollPhaseChange { _, phase in
                scrollingByHand = phase == .tracking || phase == .interacting || phase == .decelerating
            }
            // the newest record, never a count: at the window's bound a new
            // message leaves the count as it was (one in, the oldest out), and
            // an older page read changes the count but not the newest
            .onChange(of: [session.rows.last?.id, session.pending.last?.id]) { _, _ in
                if followsBottom && !scrollingByHand && !jumping && !session.detached && session.read { proxy.scrollTo("bottom", anchor: .bottom) }
            }
            .onChange(of: session.read) { _, read in
                if read { followsBottom = true; proxy.scrollTo("bottom", anchor: .bottom) }
            }
            // Drafts follow through measured height above: a token that adds
            // no line must not restart (or snap) the in-flight follow scroll.
            .scrollDisabled(jumping)
            // once scrolling is held off (the fling stopped), the jump lands
            .onChange(of: followsBottom) { _, following in
                // a row held before is never scrolled back to once let go again
                if following { anchor = nil } else { heardAtLeave = session.heard }
            }
            .onChange(of: session.detached) { _, detached in
                if detached { followsBottom = false }
            }
            .onChange(of: jumping) { _, now in
                guard now else { return }
                scrollingByHand = false
                proxy.scrollTo("bottom", anchor: .bottom)
                jumping = false
            }
            .animation(reduceMotion ? nil : .easeIn(duration: 0.2), value: session.read)
            .overlay(alignment: .bottomTrailing) {
                if (!followsBottom || session.detached) && session.read {
                    // At once, not animated: an animated scroll across rows the
                    // lazy stack has not drawn lands short of the end. A window
                    // paged back is the chat's newest page again first.
                    let fresh = session.heard - heardAtLeave
                    Button(fresh > 0 ? "\(fresh) new" : "Latest messages", systemImage: "arrow.down") {
                        Task {
                            if session.detached { await session.resetToLatest() }
                            followsBottom = true
                            jumping = true
                        }
                    }
                    .labelStyle(LatestLabel(counted: fresh > 0))
                    // its arrow and count in the page's own colour, on the app's
                    // primary tint (dark mode: white on white otherwise)
                    .foregroundStyle(Color(.systemBackground))
                    .buttonStyle(.borderedProminent).buttonBorderShape(fresh > 0 ? .capsule : .circle).padding()
                    .accessibilityIdentifier("latestMessages")
                }
            }
            .overlay { ChatEmptyState(session: session, library: library, leaving: leaving) }
            // the message just sent, over the chat: one view the whole way,
            // whatever its rows do beneath it (its sending copy replaced by
            // the one sent, the list laid out anew as replies come)
            .overlayPreferenceValue(FlightTarget.self) { place in
                GeometryReader { proxy in
                    if let flight, let place {
                        FlyingMessage(flight: flight, to: proxy[place],
                                      from: flight.from.map { $0 - proxy.frame(in: .global).minY } ?? proxy.size.height - 90)
                    }
                }
            }
        }
        // A tapped link: a page of a fragment of theirs opens in the app, as the
        // web's Open opens it beside the chat; any other, in Safari.
        .environment(\.openURL, OpenURLAction { url in
            guard let fragment = library.fragment(linkedBy: url) else { return .systemAction }
            open(fragment)
            return .handled
        })
        .background(FragmentStyle.background)
        // a bar, not an inset: no fill of its own, the chat runs on under its
        // glass, fading softly as it goes (the scroll edge effect, as at the top)
        .safeAreaBar(edge: .bottom, spacing: 0) {
            VStack(spacing: 0) {
                if let error = session.error {
                    Text(error).font(.caption).foregroundStyle(.secondary).padding(.horizontal, 20).padding(.top, 8)
                }
                HelpersBar(helpers: session.helpers, library: library, several: session.agents.count > 1)
                    .padding(.horizontal, 20)
                ComposerBar(text: Binding(get: { session.composer }, set: { session.edit($0) }), working: !session.activeTurns.isEmpty,
                    // sends go over HTTP: a reconnect never holds the composer;
                    // a first message from Home being sent here does, so it goes first
                    enabled: session.read && session.sendingFirst == nil, busy: session.attaching,
                    placeholder: session.placeholder(name: { library.agent(for: $0)?.displayTitle ?? "The agent" }),
                    attached: session.attachments.map { ($0.id, $0.name) },
                    remove: { id in session.attachments.removeAll { $0.id == id } },
                    // each file from its bytes here, an upload with its progress and Retry
                    files: AnyView(ComposerAttachments(session: session)),
                    // uploaded at once, one attaching at a time (`beginAttaching`)
                    attach: { count, read in
                        guard session.beginAttaching(count) else { return false }
                        Task { await session.attach(read) }
                        return true
                    },
                    room: session.fileRoom,
                    // a memo sends itself once recorded and put (`sendMemo`)
                    memo: { read in
                        guard session.beginAttaching(1) else { return false }
                        Task { await session.sendMemo(read) }
                        return true
                    },
                    send: {
                        await session.send()
                        // not sent (nothing to send, or why not shown): the hello again
                        if session.rows.isEmpty && session.pending.isEmpty { leaving = false }
                    }, stop: { await session.stop() },
                    steer: { recording in session.steers(recording: recording) ? { await session.steer(recording: recording) } : nil },
                    quote: session.replyTo.map { quoted in (quoted.text, { session.replyTo = nil }) },
                    focused: $composerFocused,
                    // where the composer is as Send is pressed, before the keyboard goes
                    sending: {
                        let text = session.composer.trimmingCharacters(in: .whitespacesAndNewlines)
                        if !reduceMotion && !text.isEmpty { flight = MessageFlight(text: text, from: composerTop, began: .now) }
                        leaving = true
                    })
                    .onGeometryChange(for: CGFloat.self) { $0.frame(in: .global).minY } action: { composerTop = $0 }
            }
        }
        // under the keyboard too: its rounded top corners show the chat's own
        // color, not the window's white or black
        .background(FragmentStyle.background.ignoresSafeArea())
        // Seen only once its newest messages are on screen: read, the window
        // the chat's own (not paged back), following its end; and again on
        // coming back there. Caught up on the socket is not seen.
        .task(id: "\(session.caughtUp)|\(session.chatCursor)|\(scenePhase)|\(session.read)|\(session.detached)|\(followsBottom)") {
            guard scenePhase == .active, session.caughtUp, session.read, !session.detached, followsBottom else { return }
            do { let _: JSONValue = try await session.api.request("api/fragments/\(session.fragment.name)/seen", method: "PUT") }
            catch { /* A later live cursor or foreground visit retries the read marker. */ }
        }
        .onDisappear { session.flushDraft() }
        // landed: its agent's words and work show
        // landed: its rows show where it is (a task stopped early ends nothing;
        // a later message's flight is its own)
        .task(id: flight?.began) {
            guard let began = flight?.began else { return }
            do { try await Task.sleep(until: .now + .seconds(FlyingMessage.duration - Date().timeIntervalSince(began))) } catch { return }
            if flight?.began == began { flight = nil }
        }
        // from Home: its first message, risen while the chat was made, goes
        // on from where it is (`StartingChat`), the same flight
        .onAppear {
            if let launch = library.launchFlight, launch.from != nil, launch.text == session.sendingFirst,
               Date.now.timeIntervalSince(launch.began) < FlyingMessage.duration { flight = launch }
        }
        // a chat made to write in (the sidebar's New chat) opens ready to write in
        .onAppear { if library.focusOnOpen == session.fragment.name { library.focusOnOpen = nil; composerFocused = true } }
        // the person's own agents: whose menus they may use, whose routines are theirs
        .onChange(of: library.ownedIdentities, initial: true) { _, owned in session.owned = owned }
        // and the words that @mention the agents they know, for whom a message is
        .onChange(of: library.handles, initial: true) { _, handles in session.handles = handles }
        .onChange(of: scenePhase) { _, phase in if phase != .active { session.flushDraft() } }
        .task(id: scenePhase) {
            guard scenePhase == .active else { AudioPlayback.shared.pause(); return }
            await session.run()
        }
        // a sound playing stops with its chat (a voice memo being recorded
        // stops with its ComposerBar)
        .onDisappear { AudioPlayback.shared.stop() }
    }
}

/// The Latest pill: its arrow alone, or with how many messages came.
private struct LatestLabel: LabelStyle {
    let counted: Bool
    func makeBody(configuration: Configuration) -> some View {
        if counted { HStack(spacing: 6) { configuration.icon; configuration.title }.font(.footnote.weight(.semibold)) }
        else { configuration.icon }
    }
}

struct ChatRows: View {
    let session: ChatSession
    let library: Library
    let open: (FragmentSummary) -> Void
    /// The words of a message of theirs still flying to its place
    /// (`FlyingMessage`): its row waits unseen, and the agents' drafts and
    /// working lines wait for it to land.
    var flying: String? = nil

    /// A finished turn's summary ("XP brewed · 22s") and the reply right
    /// after it, that turn's own, are one: the summary heads the reply in
    /// place of its name, and has no row of its own. A reply of another turn
    /// (the same agent's next, after one with no reply) keeps its own name.
    /// `folded`: the summaries' records; `by`: each reply's summary, by its
    /// record's id.
    static func leads(_ rows: [ChatItem], cards: [String: ToolCard]) -> (folded: Set<String>, by: [String: ToolCard]) {
        var folded = Set<String>(), by: [String: ToolCard] = [:]
        for (index, item) in rows.enumerated().dropLast() {
            guard case .record(let record) = item, let card = cards[record.id], !card.running, card.words == nil,
                  case .record(let next) = rows[index + 1], next.isMessage, next.principal == card.turn.agent, next.turn == card.turn.id, cards[next.id] == nil
            else { continue }
            folded.insert(record.id); by[next.id] = card
        }
        return (folded, by)
    }

    var body: some View {
        let faces = library.agentsByIdentity
        let you = session.principal
        let leads = Self.leads(session.rows, cards: session.activity.cards)
        ForEach(session.rows) { item in
            switch item {
            case .record(let record) where leads.folded.contains(record.id):
                // its summary heads the reply after it (`leads`)
                EmptyView()
            case .record(let record):
                let links = record.isMessage ? MessageLinks.find(in: record.text, markdown: record.principal != you) : []
                ChatRow(record: record, isYou: record.principal == you, agent: faces[record.principal], card: session.activity.cards[record.id],
                        lead: leads.by[record.id],
                        queued: session.activity.queued.contains(record.id),
                        links: links, opens: links.compactMap(library.fragment(linkedBy:)).reduce(into: []) { kept, app in if !kept.contains(where: { $0.name == app.name }) { kept.append(app) } },
                        api: session.api, fragment: session.fragment.name, reply: { session.replyTo = $0 }, open: open,
                        flying: record.principal == you && record.text.trimmingCharacters(in: .whitespacesAndNewlines) == flying,
                        question: session.activity.prompts[record.id], answering: session.answering[record.id], me: you,
                        answer: { option, words in Task { await session.answer(record, option: option, words: words) } })
                    .equatable()
            case .draft(let key):
                DraftRow(session: session, library: library, key: key)
                    .opacity(flying == nil ? 1 : 0).animation(.easeIn(duration: 0.25), value: flying == nil)
            case .hint(let hint):
                HintRow(session: session, library: library, hint: hint)
                    .opacity(flying == nil ? 1 : 0).animation(.easeIn(duration: 0.25), value: flying == nil)
            }
        }
    }
}

/// One record of a chat as shown: drawn again only when what it shows
/// changes (its record, whose it is, its agent's name and face).
struct ChatRow: View, Equatable {
    let record: ChannelRecord
    let isYou: Bool
    let agent: FragmentSummary?
    var card: ToolCard? = nil
    /// The finished turn it answers, heading it in place of its agent's
    /// name: its picture, "XP brewed · 22s", and its steps (`ChatRows.leads`).
    var lead: ToolCard? = nil
    /// A person's message waiting for its agent's running turn (chat.js `queued`).
    var queued = false
    /// The web addresses in its words, and the fragments of theirs among
    /// them, each with an Open of its own, as the web's chat gives one.
    var links: [URL] = []
    var opens: [FragmentSummary] = []
    let api: FragmentAPI
    let fragment: String
    let reply: (ChannelRecord) -> Void
    var open: (FragmentSummary) -> Void = { _ in }
    /// Its words are flying to it (`FlyingMessage`): unseen, its place told.
    var flying = false
    /// A question's state, the option sent for it, who's looking, and how to answer it.
    var question: PromptState?
    var answering: String?
    var me = ""
    var answer: (_ option: String, _ words: String?) -> Void = { _, _ in }

    nonisolated static func == (a: ChatRow, b: ChatRow) -> Bool {
        a.record == b.record && a.isYou == b.isYou && a.agent == b.agent && a.fragment == b.fragment && a.card == b.card && a.lead == b.lead
            && a.queued == b.queued && a.links == b.links && a.opens == b.opens && a.flying == b.flying
            && a.question == b.question && a.answering == b.answering && a.me == b.me
    }

    var body: some View {
        if record.isMessage {
            let files = attachments
            VStack(alignment: .leading, spacing: 8) {
                // over the words' held card (unseen in place), which reaches past them
                if let lead, !isYou { WorkingIndicator(card: lead, agent: agent).zIndex(1) }
                // a message of files alone is its files, without an empty bubble
                if !(isYou && files.count > 0 && record.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty) {
                    MessageView(text: record.text, isYou: isYou, agent: agent, named: lead == nil)
                        .anchorPreference(key: FlightTarget.self, value: .bounds) { flying ? $0 : nil }
                        // an agent's words have no bubble: held, they lift on
                        // a card of the chat's own color (unseen in place),
                        // as a person's lift on theirs (FIN-442)
                        .padding(isYou ? 0 : 14)
                        .background(isYou ? .clear : FragmentStyle.background, in: RoundedRectangle(cornerRadius: 20))
                        .contentShape(.contextMenuPreview, RoundedRectangle(cornerRadius: 20))
                        .contextMenu {
                            Button("Reply", systemImage: "arrowshape.turn.up.left") { reply(record) }
                            Button("Copy", systemImage: "doc.on.doc") { UIPasteboard.general.string = record.text }
                            ShareLink(item: record.text) { Label("Share", systemImage: "square.and.arrow.up") }
                            if links.count == 1, let link = links.first {
                                Button("Copy link", systemImage: "link") { UIPasteboard.general.url = link }
                                ShareLink(item: link) { Label("Share link", systemImage: "square.and.arrow.up.on.square") }
                            } else if !links.isEmpty {
                                Menu("Links", systemImage: "link") {
                                    ForEach(links, id: \.self) { link in
                                        Menu(link.host() ?? link.absoluteString) {
                                            Button("Copy link", systemImage: "link") { UIPasteboard.general.url = link }
                                            ShareLink(item: link) { Label("Share link", systemImage: "square.and.arrow.up.on.square") }
                                        }
                                    }
                                }
                            }
                        }
                        .padding(isYou ? 0 : -14)
                }
                if !opens.isEmpty {
                    // each app it names, a large glass pill with the app's own
                    // icon: a secondary action, under the words, one per line
                    VStack(alignment: .leading, spacing: 8) {
                        ForEach(opens) { app in
                            Button { open(app) } label: {
                                HStack(spacing: 10) {
                                    FragmentIcon(fragment: app, fallback: "app", size: 26)
                                        .clipShape(RoundedRectangle(cornerRadius: 7, style: .continuous))
                                    Text("Open \(app.displayTitle)").font(.body.weight(.semibold)).lineLimit(1)
                                    Image(systemName: "arrow.up.forward").font(.footnote.weight(.bold)).foregroundStyle(.secondary)
                                }
                                .padding(.leading, 10).padding(.trailing, 18).frame(height: 50)
                                // a fine rim inside the glass, so it swells with it on a press
                                .background {
                                    Capsule().strokeBorder(LinearGradient(colors: [.white.opacity(0.6), .white.opacity(0.05), .white.opacity(0.35)],
                                                                          startPoint: .top, endPoint: .bottom), lineWidth: 0.75)
                                }
                                .glassEffect(.regular.interactive(), in: .capsule)
                                .contentShape(.capsule)
                            }
                            .buttonStyle(.plain)
                            .accessibilityLabel("Open \(app.displayTitle)")
                            .accessibilityIdentifier("openLinked-\(app.name)")
                        }
                    }
                    .padding(.top, 4)
                }
                if !files.isEmpty { MessageAttachments(attachments: files, isYou: isYou, api: api, fragment: fragment) }
                HStack(spacing: 8) {
                    // its agent answers it after the turn it is in now
                    if queued { Label("Queued", systemImage: "clock").font(.caption2).foregroundStyle(.secondary).accessibilityIdentifier("queued") }
                    Text(Date(timeIntervalSince1970: Double(record.at) / 1000), style: .time).font(.caption2).foregroundStyle(.tertiary)
                }
            }
            .opacity(flying ? 0 : 1)
        } else if let command = record.command {
            // a command, as it was typed: its name, then its words (chat.js `userMessage`)
            VStack(alignment: .leading, spacing: 8) {
                CommandView(command: command, args: record.body["args"].string ?? "", isYou: isYou)
                    .frame(maxWidth: .infinity, alignment: isYou ? .trailing : .leading)
                Text(Date(timeIntervalSince1970: Double(record.at) / 1000), style: .time).font(.caption2).foregroundStyle(.tertiary)
            }
        } else if let card {
            VStack(alignment: .leading, spacing: 20) {
                if let words = card.words { MessageView(text: words, isYou: false, agent: agent) }
                WorkingIndicator(card: card, agent: agent)
            }
        } else if record.body["kind"].string == "turn.prompt" {
            QuestionView(record: record, agent: agent, state: question, sent: answering, me: me, answer: answer)
        } else {
            WorkRecordView(record: record)
        }
    }
    private var attachments: [ChatAttachment] {
        record.body["attachments"].array.compactMap { value in
            guard let data = try? JSONEncoder().encode(value) else { return nil }
            return try? JSONDecoder().decode(ChatAttachment.self, from: data)
        }
    }
}

/// A message just sent: its words, the composer's top on screen as it went
/// (none: from Home, the chat's foot), and when.
struct MessageFlight: Equatable {
    let text: String
    let from: CGFloat?
    let began: Date
}

/// Where the message flying lands: its row's bubble, unseen until it does.
/// Home's message, being sent: as the chat being made shows it, and as the
/// chat does once open, in the same place.
private struct SendingFirstRow: View {
    let text: String
    var flying = false
    var body: some View {
        VStack(alignment: .trailing, spacing: 6) {
            MessageView(text: text, isYou: true)
                .anchorPreference(key: FlightTarget.self, value: .bounds) { flying ? $0 : nil }
            Text("Sending…").font(.caption).foregroundStyle(.secondary)
        }
        .opacity(flying ? 0 : 1)
        .frame(maxWidth: .infinity, alignment: .trailing)
    }
}

/// A chat being made for Home's message: the message already where the
/// chat will have it (laid out as the chat's first row is, under its top
/// bar), risen there from Home's composer, and the chat's composer beneath,
/// waiting; the chat opens over it alike.
struct StartingChat: View {
    let text: String
    let flight: MessageFlight?
    let agent: FragmentSummary?
    @State private var landed = false
    private var flying: Bool { flight?.from != nil && !landed }
    var body: some View {
        VStack(alignment: .leading, spacing: 24) {
            Color.clear.frame(height: 1)
            SendingFirstRow(text: text, flying: flying)
        }
        .frame(maxWidth: 660, alignment: .leading)
        .padding(.horizontal, 20).padding(.top, 24).frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .overlayPreferenceValue(FlightTarget.self) { place in
            GeometryReader { proxy in
                if flying, let flight, let place, let from = flight.from {
                    FlyingMessage(flight: flight, to: proxy[place], from: from - proxy.frame(in: .global).minY)
                }
            }
        }
        .safeAreaBar(edge: .bottom, spacing: 0) {
            ComposerBar(text: .constant(""), enabled: false, placeholder: "Message \(agent?.displayTitle ?? "your agent")",
                        attached: [], remove: { _ in }, attach: { _, _ in false }, room: 0, memo: { _ in false }, send: {})
                .allowsHitTesting(false)
        }
        .background(FragmentStyle.background.ignoresSafeArea())
        .task {
            guard let flight else { return }
            try? await Task.sleep(for: .seconds(max(0, FlyingMessage.duration - Date.now.timeIntervalSince(flight.began))))
            landed = true
        }
        .accessibilityIdentifier("startingChat")
    }
}

private struct FlightTarget: PreferenceKey {
    static let defaultValue: Anchor<CGRect>? = nil
    static func reduce(value: inout Anchor<CGRect>?, nextValue: () -> Anchor<CGRect>?) { value = value ?? nextValue() }
}

/// A message just sent rising from the composer to its place, over the
/// chat: up from just above the composer's top, out to the left and back
/// in a soft arc, lifting off gently and landing gently. One view the whole way,
/// placed by the time since it went: its row beneath (the copy sending,
/// then the one sent) waits unseen, and shows as it lands, where it lands.
struct FlyingMessage: View {
    static let duration = 0.7
    let flight: MessageFlight
    /// Its place and the composer's top, in this view's space.
    let to: CGRect
    let from: CGFloat
    var body: some View {
        TimelineView(.animation) { context in
            let time = min(1, max(0, context.date.timeIntervalSince(flight.began) / Self.duration))
            // what's left of the way, eased in and out
            let way = 1 - (time < 0.5 ? 4 * pow(time, 3) : 1 - pow(2 - 2 * time, 3) / 2)
            let rise = max(0, from - 12 - to.maxY)
            MessageView(text: flight.text, isYou: true)
                .frame(width: to.width, height: to.height)
                .scaleEffect(1 - 0.04 * way, anchor: .bottomTrailing)
                .position(x: to.midX - 22 * sin(way * .pi), y: to.midY + rise * way)
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
}

private struct PendingRows: View {
    let session: ChatSession
    /// The words flying to their place (`FlyingMessage`): their row waits unseen.
    var flying: String? = nil
    var body: some View {
        if let first = session.sendingFirst, session.pending.isEmpty { SendingFirstRow(text: first, flying: first == flying) }
        ForEach(session.pending) { pending in
            VStack(alignment: .trailing, spacing: 6) {
                if let command = pending.command { CommandView(command: command, args: pending.text, isYou: true) }
                else if !pending.text.isEmpty || pending.attachments.isEmpty {
                    MessageView(text: pending.text, isYou: true)
                        .anchorPreference(key: FlightTarget.self, value: .bounds) { pending.text == flying ? $0 : nil }
                }
                // its files from their bytes on this iPhone, as they will show once sent
                if !pending.attachments.isEmpty {
                    MessageAttachments(attachments: pending.attachments, isYou: true, api: session.api, fragment: session.fragment.name)
                }
                if let refused = pending.refused {
                    Button("Not sent: \(refused) Tap to edit", systemImage: "pencil") {
                        session.reopen(pending)
                    }.font(.caption).accessibilityIdentifier("editRefused")
                } else if pending.failed {
                    Button("Not sent. Tap to retry", systemImage: "arrow.clockwise") {
                        Task { await session.retry(pending) }
                    }.font(.caption).accessibilityIdentifier("retry")
                } else { Text("Sending…").font(.caption).foregroundStyle(.secondary) }
            }
            .opacity(pending.command == nil && pending.text == flying ? 0 : 1)
            .frame(maxWidth: .infinity, alignment: .trailing)
        }
    }
}

/// A reply being written, in its place (after its turn's latest record):
/// only it observes the draft's words, so they redraw it alone.
private struct DraftRow: View {
    let session: ChatSession
    let library: Library
    let key: TurnKey
    var body: some View {
        if let draft = session.drafts.first(where: { $0.turn == key.id && $0.principal == key.agent }) {
            MessageView(text: draft.text, isYou: false, agent: library.agent(for: draft.principal), streaming: true)
                // A tap as words arrive, paced by the bridge's draft interval;
                // a draft read already written, or cut back, stays quiet.
                .sensoryFeedback(.impact(flexibility: .soft, intensity: 0.4), trigger: draft.text.utf8.count) { old, new in new > old }
        }
    }
}

/// A running turn's working line (or its question's), in its place.
private struct HintRow: View {
    let session: ChatSession
    let library: Library
    let hint: WorkingHint
    var body: some View {
        WorkingIndicator(hints: [hint], library: library, principal: session.principal,
                         phase: library.phase(of: hint.id.agent), present: Set(session.presence.values))
    }
}

/// A post awaiting its agent's claim, at the chat's end.
private struct WorkingLine: View {
    let session: ChatSession
    let library: Library
    var body: some View {
        WorkingIndicator(hints: session.workingHints, library: library, principal: session.principal,
                         phase: session.workingHints.first.map { library.phase(of: $0.id.agent) } ?? library.computerPhase, present: Set(session.presence.values))
    }
}

/// A person's command for an agent's runtime, as typed: `/name words`.
struct CommandView: View {
    let command: String
    let args: String
    let isYou: Bool
    /// Theirs in the bubble colour they picked (Settings' Appearance).
    @AppStorage(Appearance.bubbleKey) private var bubble = Appearance.Bubble.standard
    var body: some View {
        Text("\(Text("/\(command)").font(.body.monospaced()).foregroundStyle(.secondary))\(args.isEmpty ? "" : " " + args)")
            .lineSpacing(5).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
            .foregroundStyle(isYou ? bubble.text : .primary)
            .padding(14)
            .bubbleGlass(isYou ? bubble : .standard)
            .padding(.leading, isYou ? 44 : 0)
            .accessibilityIdentifier("command")
    }
}

/// Until the chat is first read to its end, it is loading: never shown as a
/// chat with nothing in it, which it may not be, nor its backlog streaming
/// in. Read and empty, it is a fresh start.
private struct ChatEmptyState: View {
    let session: ChatSession
    let library: Library
    var leaving = false
    var body: some View {
        let empty = session.rows.isEmpty && session.pending.isEmpty && session.drafts.isEmpty && session.activeTurns.isEmpty
            && session.sendingFirst == nil && !session.attaching
        Group {
            // its agent from the first: hopping while the chat is read, then
            // still where it is (empty) or faded into its messages
            if !session.read || empty {
                AgentHello(agents: library.agents(in: session.fragment), loading: !session.read)
                    // a message sent: gone in the next frame's fade, not
                    // first carried down with the keyboard
                    .opacity(session.read && leaving ? 0 : 1)
                    .animation(.easeOut(duration: 0.12), value: leaving)
                    .transition(.opacity)
            }
        }
        .animation(.easeInOut(duration: 0.25), value: session.read)
    }
}

/// A chat's agent, before its first words: its face, turning with the phone
/// as the glass logo does (`GlassTilt`), and "Talk to XP" (two or more: the
/// first's face, each named). While the chat is on its way (`loading`) the
/// face hops, on the time of day, so a hello drawn anew as the chat opens
/// goes on in step; once read, the hop settles. It sits in the middle of what
/// shows, so it rises with the keyboard as the keyboard comes.
struct AgentHello: View {
    let agents: [FragmentSummary]
    var loading = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.scenePhase) private var scenePhase
    @State private var tilt = GlassTilt()
    @State private var settled: Date?
    /// Where its face is on screen, for the working line's to start from.
    @State private var faceFrame: CGRect = .zero
    private var still: Bool { reduceMotion || scenePhase != .active }

    var body: some View {
        TimelineView(.animation(paused: still)) { timeline in
            let now = timeline.date
            // the hop: full while loading, easing out over a moment once read
            let hops = loading ? 1 : settled.map { max(0, 1 - now.timeIntervalSince($0) / 0.45) } ?? 0
            let hop = still ? 0 : -12 * hops * abs(sin(.pi * now.timeIntervalSinceReferenceDate / 0.62))
            let turn = still ? .zero : tilt.frame(now, place: nil).tilt
            VStack(spacing: 14) {
                AgentAvatar(agent: agents.first, size: 88, round: true)
                    // a light across it, from the side the phone tips toward
                    .overlay {
                        Circle().fill(RadialGradient(colors: [.white.opacity(0.32), .clear],
                                                     center: UnitPoint(x: 0.35 - turn.x * 0.6, y: 0.2 - turn.y * 0.6),
                                                     startRadius: 0, endRadius: 60))
                            .blendMode(.plusLighter).allowsHitTesting(false)
                    }
                    .rotation3DEffect(.radians(turn.x * 0.9), axis: (x: 0, y: 1, z: 0), perspective: 0.5)
                    .rotation3DEffect(.radians(-turn.y * 0.9), axis: (x: 1, y: 0, z: 0), perspective: 0.5)
                    .shadow(color: .black.opacity(0.14), radius: 10, x: -turn.x * 14, y: 5 - turn.y * 14)
                    .offset(y: hop)
                    .onGeometryChange(for: CGRect.self) { $0.frame(in: .global) } action: { frame in
                        faceFrame = frame
                        if !loading { FaceHandoff.show(agents.first?.name, at: frame) }
                    }
                Text("Talk to \(agents.isEmpty ? "your agent" : ListFormatter.localizedString(byJoining: agents.map(\.displayTitle)))")
                    .font(.title3.weight(.semibold)).multilineTextAlignment(.center)
            }
        }
        .padding(.horizontal, 32)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier(loading ? "chatLoading" : "chatEmpty")
        .onChange(of: loading) { _, now in
            if !now { settled = Date(); FaceHandoff.show(agents.first?.name, at: faceFrame) }
        }
        // gone, read (its first words sent): its face to the working line's
        .onDisappear { if !loading { FaceHandoff.leave(agents.first?.name) } }
        .task(id: still) { if still { tilt.stop() } else { tilt.start() } }
        .onDisappear { tilt.stop() }
    }
}

/// A chat on its way: a quiet spinner, faded in.
struct ChatLoadingView: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var shown = false
    var body: some View {
        ProgressView()
            .controlSize(.large)
            .opacity(shown ? 1 : 0)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .onAppear { withAnimation(reduceMotion ? nil : .easeIn(duration: 0.4).delay(0.15)) { shown = true } }
            .accessibilityLabel("Loading this chat")
            .accessibilityIdentifier("chatLoading")
    }
}

struct MessageView: View {
    let text: String
    let isYou: Bool
    var agent: FragmentSummary? = nil
    var streaming = false
    /// Theirs in the bubble colour they picked (Settings' Appearance).
    @AppStorage(Appearance.bubbleKey) private var bubble = Appearance.Bubble.standard
    /// An agent's: its picture and name above it (not when a turn's summary heads it).
    var named = true
    /// The name line: the working line's size, so a reply's head reads as its summary's.
    @ScaledMetric(relativeTo: .subheadline) private var nameSize = 15.0

    var body: some View {
        HStack(alignment: .top, spacing: 0) {
            if isYou { Spacer(minLength: 44) }
            VStack(alignment: .leading, spacing: 8) {
                if !isYou && named {
                    HStack(spacing: 8) {
                        // a circle, as the working line's is: the same face, working and done
                        AgentAvatar(agent: agent, size: nameSize + 5, round: true)
                        Text(agent?.displayTitle ?? "Agent").font(.system(size: nameSize)).foregroundStyle(.secondary)
                        // drawn by SwiftUI, never a UIKit spinner: a platform view
                        // in the lazy stack's rows was in each layout pass of a
                        // stuck one (100% CPU) seen while scrolling up mid-reply
                        if streaming {
                            Image(systemName: "ellipsis").font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                                .symbolEffect(.variableColor.iterative, options: .repeating)
                                .accessibilityLabel("Replying")
                        }
                    }
                }
                if isYou {
                    // its words and links in the bubble's own text colour
                    Text(MessageLinks.linked(AttributedString(text))).font(.body).lineSpacing(5).textSelection(.enabled)
                        .fixedSize(horizontal: false, vertical: true)
                        .foregroundStyle(bubble.text).tint(bubble == .standard ? nil : bubble.text)
                } else { MarkdownText(text: text) }
            }
            .padding(isYou ? 14 : 0)
            .background { if isYou { Color.clear.bubbleGlass(bubble) } }
            if !isYou { Spacer(minLength: 8) }
        }
        .frame(maxWidth: .infinity, alignment: isYou ? .trailing : .leading)
        .accessibilityElement(children: .combine)
    }
}

/// An agent's question (`turn.prompt`, docs/chat-records.md): its words as
/// the agent says anything, and under them its options, each a glass button
/// only whom it asks may press (decision 42): two to a row when both are
/// short, else one across. One answered in words opens a field in its place.
/// Once answered, the one chosen stays, marked, the rest faded; closed
/// otherwise, it says why (chat.js `promptNode`).
struct QuestionView: View {
    let record: ChannelRecord
    let agent: FragmentSummary?
    let state: PromptState?
    /// The option sent from this iPhone, until the closing says.
    let sent: String?
    let me: String
    let answer: (_ option: String, _ words: String?) -> Void
    /// The option answered in words whose field is open, and its words.
    @State private var wording: String?
    @State private var words = ""
    @State private var sentWords: String?
    @FocusState private var typing: Bool

    struct Option: Identifiable {
        let id: String, label: String, style: String?, words: Bool, computer: Bool
    }
    private var options: [Option] {
        record.body["options"].array.prefix(8).compactMap { o in
            guard let id = o["id"].string else { return nil }
            return Option(id: id, label: o["label"].string ?? id, style: o["style"].string,
                          words: o["words"] == .bool(true), computer: o["computer"] == .bool(true))
        }
    }
    private var closing: ChannelRecord? { state?.closing }
    private var expired: Bool {
        guard case .number(let at) = record.body["expiresAt"] else { return false }
        return Date.now.timeIntervalSince1970 * 1000 > at
    }
    private var open: Bool { closing == nil && !expired && state?.stopped != true }
    /// Whom it asks, while it's open (chat.js `mayAnswer`).
    private var theirs: Bool { open && record.body["asks"].string == me }
    private var chosen: String? { closing?.body["outcome"].string == "answered" ? closing?.body["option"].string : sent }
    private var pressable: Bool { theirs && sent == nil }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            MessageView(text: record.text, isYou: false, agent: agent, named: false)
            if !options.isEmpty {
                OptionRows {
                    ForEach(options) { option in
                        if wording == option.id && pressable { wordsField(option) } else { button(option) }
                    }
                }
                .animation(.smooth(duration: 0.3), value: wording)
                .animation(.smooth(duration: 0.3), value: chosen)
            }
            if let note {
                Text(note).font(.footnote).foregroundStyle(.secondary).frame(maxWidth: .infinity, alignment: .center)
            }
        }
        .sensoryFeedback(.selection, trigger: sent)
        .accessibilityElement(children: .contain).accessibilityIdentifier("question")
    }

    private func button(_ option: Option) -> some View {
        let picked = chosen == option.id
        let enabled = pressable && !option.computer
        return Button {
            if option.words { wording = option.id; typing = true } else { answer(option.id, nil) }
        } label: {
            HStack(spacing: 8) {
                if picked { Image(systemName: "checkmark").font(.subheadline.weight(.bold)) }
                Text(picked && option.words ? (closing?.body["text"].string ?? sentWords ?? option.label) : option.label)
            }
            .font(.body.weight(option.style == "primary" || picked ? .semibold : .medium))
            .foregroundStyle(option.style == "danger" ? Color.red : Color.primary)
            .multilineTextAlignment(.center)
            .padding(.horizontal, 16).padding(.vertical, 13)
            .frame(maxWidth: .infinity, minHeight: 50)
            .contentShape(.rect(cornerRadius: 22))
        }
        .buttonStyle(.plain)
        .glassEffect(.regular.interactive(enabled), in: .rect(cornerRadius: 22))
        .opacity(chosen != nil ? (picked ? 1 : 0.35) : open ? (enabled ? 1 : 0.55) : 0.45)
        .allowsHitTesting(enabled)
        .accessibilityAddTraits(picked ? .isSelected : [])
        .accessibilityIdentifier("option-\(option.id)")
    }

    private func wordsField(_ option: Option) -> some View {
        let ready = !words.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        return HStack(spacing: 10) {
            TextField(option.label, text: $words, axis: .vertical)
                .lineLimit(1...5).focused($typing).submitLabel(.send).onSubmit(sendWords)
            Button(action: sendWords) {
                Image(systemName: "arrow.up").font(.system(size: 15, weight: .semibold))
                    .foregroundStyle(Color(uiColor: .systemBackground))
                    .frame(width: 30, height: 30).background(Circle().fill(Color.primary.opacity(ready ? 1 : 0.25)))
            }
            .buttonStyle(.plain).disabled(!ready)
            .accessibilityLabel("Send answer").accessibilityIdentifier("sendAnswer")
        }
        .padding(.leading, 16).padding(.trailing, 10).padding(.vertical, 10)
        .frame(minHeight: 50)
        .glassEffect(.regular, in: .rect(cornerRadius: 22))
        .layoutValue(key: OptionRows.Wide.self, value: true)
    }

    private func sendWords() {
        let said = words.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let option = wording, !said.isEmpty, pressable else { return }
        sentWords = said; typing = false
        answer(option, said)
    }

    private var note: String? {
        switch closing?.body["outcome"].string {
        case "answered": return nil
        case "expired": return "Expired: no answer in time"
        case "history_unavailable": return "Not acted on: ask again"
        case .some: return "Stopped"
        case nil:
            if !open { return state?.stopped == true ? "Stopped" : "Expired: no answer in time" }
            if record.body["asks"].string != me { return "Only its owner can answer this." }
            if sent != nil { return "Sent…" }
            if options.contains(where: \.computer) { return "Open this chat on the web to answer this." }
            return nil
        }
    }
}

/// A question's options, two to a row when both fit half the width on one
/// line, else each across the whole width (a field typing an answer, too).
struct OptionRows: Layout {
    var spacing: CGFloat = 10
    struct Wide: LayoutValueKey { static let defaultValue = false }

    private func rows(_ subviews: Subviews, width: CGFloat) -> [[Int]] {
        let half = (width - spacing) / 2
        let fits = { (i: Int) in !subviews[i][Wide.self] && subviews[i].sizeThatFits(.unspecified).width <= half }
        var rows: [[Int]] = [], i = 0
        while i < subviews.count {
            if i + 1 < subviews.count, fits(i), fits(i + 1) { rows.append([i, i + 1]); i += 2 } else { rows.append([i]); i += 1 }
        }
        return rows
    }
    private func height(_ row: [Int], _ subviews: Subviews, width: CGFloat) -> CGFloat {
        let each = row.count == 2 ? (width - spacing) / 2 : width
        return row.map { subviews[$0].sizeThatFits(ProposedViewSize(width: each, height: nil)).height }.max() ?? 0
    }
    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let width = proposal.width ?? 320
        let rows = rows(subviews, width: width)
        let total = rows.reduce(0) { $0 + height($1, subviews, width: width) } + spacing * CGFloat(max(0, rows.count - 1))
        return CGSize(width: width, height: total)
    }
    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var y = bounds.minY
        for row in rows(subviews, width: bounds.width) {
            let each = row.count == 2 ? (bounds.width - spacing) / 2 : bounds.width
            let rowHeight = height(row, subviews, width: bounds.width)
            for (k, i) in row.enumerated() {
                subviews[i].place(at: CGPoint(x: bounds.minX + CGFloat(k) * (each + spacing), y: y), anchor: .topLeading,
                                  proposal: ProposedViewSize(width: each, height: rowHeight))
            }
            y += rowHeight + spacing
        }
    }
}

struct WorkRecordView: View {
    let record: ChannelRecord
    var body: some View {
        if record.body["kind"].string == "turn.step" {
            DisclosureGroup {
                Text(record.body["args"].string ?? "").font(.caption.monospaced()).textSelection(.enabled)
                Text(record.body["excerpt"].string ?? "").font(.caption).textSelection(.enabled)
            } label: {
                Label(record.body["tool"].string ?? "Working", systemImage: "checkmark.circle")
                    .font(.callout).foregroundStyle(.secondary)
            }
            .padding(14).background(FragmentStyle.surface, in: RoundedRectangle(cornerRadius: 14))
        } else if record.body["kind"].string == "turn.end", let error = record.body["error"].string {
            Label(error, systemImage: "exclamationmark.circle").font(.callout).foregroundStyle(.secondary)
        } else if record.body["kind"].string == "turn.end", record.body["status"].string == "stopped" {
            Text("Response stopped").font(.footnote).foregroundStyle(.secondary)
        }
    }
}
