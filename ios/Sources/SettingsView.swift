import SwiftUI
import UserNotifications

enum SettingsSection: String, CaseIterable, Identifiable {
    case account = "Account", billing = "Billing", computer = "Computer", agents = "Agents", skills = "Skills", connections = "Connections", developer = "Build with Claude Code or Codex", data = "Your data", device = "This iPhone"
    var id: String { rawValue }
    var icon: String {
        switch self {
        case .account: "person.crop.circle"
        case .billing: "creditcard"
        case .computer: "desktopcomputer"
        case .agents: "person.2"
        case .skills: "sparkles"
        case .connections: "point.3.connected.trianglepath.dotted"
        case .developer: "terminal"
        case .data: "square.and.arrow.down"
        case .device: "iphone"
        }
    }
}

/// How the app looks, kept on this iPhone (Settings' Appearance): light,
/// dark or as the system is, and the face the agent's words are set in.
enum Appearance {
    static let themeKey = "appearance.theme"
    static let agentFontKey = "appearance.agentFont"
    static let sidebarChatsKey = "appearance.sidebarChats"

    /// What the sidebar lists of the person's chats: each with its last
    /// words, its title alone, or none (search and History still find them).
    enum SidebarChats: String, CaseIterable, Identifiable {
        case full, titles, hidden
        var id: String { rawValue }
        var label: String { switch self { case .full: "Full"; case .titles: "Titles"; case .hidden: "Hidden" } }
        var icon: String { switch self { case .full: "text.alignleft"; case .titles: "list.bullet"; case .hidden: "eye.slash" } }
        var note: String {
            switch self {
            case .full: "Each chat in the sidebar shows its title and its last message."
            case .titles: "Each chat in the sidebar shows its title alone."
            case .hidden: "The sidebar lists no chats: your agents, search and History are still there."
            }
        }
    }
    static let bubbleKey = "appearance.bubble"

    /// The person's own message bubbles: the app's soft grey, or one of the
    /// system's colours with white words on it.
    enum Bubble: String, CaseIterable, Identifiable {
        case standard, blue, green, purple, orange, pink, graphite
        var id: String { rawValue }
        var label: String { rawValue == "standard" ? "Default" : rawValue.capitalized }
        /// Light: the colour itself, darkened where needed so white words
        /// on it reach 3:1 (WCAG's floor for large text and UI). Dark: a quiet
        /// tint of it, near the grey bubble's depth, white words well clear.
        var fill: Color {
            func pair(_ light: (Int, Int, Int), _ dark: (Int, Int, Int)) -> Color {
                Color(uiColor: UIColor { traits in
                    let (r, g, b) = traits.userInterfaceStyle == .dark ? dark : light
                    return UIColor(red: CGFloat(r) / 255, green: CGFloat(g) / 255, blue: CGFloat(b) / 255, alpha: 1)
                })
            }
            switch self {
            case .standard: return FragmentStyle.bubble
            case .blue: return pair((0, 122, 255), (41, 65, 92))          // 4.0:1, 10.5:1
            case .green: return pair((41, 158, 71), (41, 92, 54))         // 3.5:1, 7.8:1
            case .purple: return pair((175, 82, 222), (75, 41, 92))       // 4.1:1, 11.9:1
            case .orange: return pair((201, 118, 0), (92, 71, 41))        // 3.5:1, 8.8:1
            case .pink: return pair((255, 45, 85), (92, 41, 51))          // 3.7:1, 11.5:1
            case .graphite: return pair((137, 137, 142), (74, 74, 78))    // 3.5:1, 8.8:1
            }
        }
        /// Its name in a sentence ("a blue chat bubble").
        var named: String { self == .standard ? "the default" : (self == .orange ? "an " : "a ") + rawValue }
        /// Its words: the page's own on the grey, white on a colour.
        var text: Color { self == .standard ? .primary : .white }
    }

    /// `change` under a still picture of the screen as it was, which then
    /// fades away: the new look dissolves in, slow and soft, where the
    /// system's own switch of light and dark is instant.
    @MainActor static func crossfade(_ change: () -> Void) {
        let window = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
            .flatMap(\.windows).first { $0.isKeyWindow }
        guard let window, let still = window.snapshotView(afterScreenUpdates: false) else { change(); return }
        still.isUserInteractionEnabled = false
        window.addSubview(still)
        change()
        let slow = !UIAccessibility.isReduceMotionEnabled
        UIView.animate(withDuration: slow ? 0.7 : 0.25, delay: 0.05, options: [.curveEaseInOut]) { still.alpha = 0 } completion: { _ in
            still.removeFromSuperview()
        }
    }

    enum Theme: String, CaseIterable, Identifiable {
        case system, light, dark
        var id: String { rawValue }
        var label: String { switch self { case .system: "System"; case .light: "Light"; case .dark: "Dark" } }
        var icon: String { switch self { case .system: "circle.lefthalf.filled"; case .light: "sun.max"; case .dark: "moon" } }
        /// None: the system's own, following it as it changes.
        var scheme: ColorScheme? { switch self { case .system: nil; case .light: .light; case .dark: .dark } }
    }

    /// The agent's words: New York, San Francisco or SF Mono, the system's
    /// own faces (a code block stays mono whichever).
    enum AgentFont: String, CaseIterable, Identifiable {
        case serif, standard, mono
        var id: String { rawValue }
        var label: String { switch self { case .serif: "Serif"; case .standard: "Default"; case .mono: "Mono" } }
        var design: Font.Design { switch self { case .serif: .serif; case .standard: .default; case .mono: .monospaced } }
        /// Its words' size: mono's letters run wider, so it's set a size down.
        var body: Font { self == .mono ? .subheadline : .body }
        var heading: Font { self == .mono ? .headline : .title3 }
    }
}

/// Settings' Appearance page: the theme and the agent's font, kept on this
/// iPhone (`Appearance`).
struct AppearanceSettings: View {
    @AppStorage(Appearance.themeKey) private var theme = Appearance.Theme.system
    @AppStorage(Appearance.agentFontKey) private var agentFont = Appearance.AgentFont.standard
    @AppStorage(Appearance.sidebarChatsKey) private var sidebarChats = Appearance.SidebarChats.full
    @AppStorage(Appearance.bubbleKey) private var bubble = Appearance.Bubble.standard
    var body: some View {
        List {
            Section("Theme") {
                // a new theme dissolves in over the old, never at once
                GlassSegments(selection: Binding(get: { theme }, set: { new in Appearance.crossfade { theme = new } }),
                              options: Appearance.Theme.allCases) { option in
                    Label(option.label, systemImage: option.icon)
                }
                .accessibilityIdentifier("appearanceTheme")
            }
            Section {
                // each named in its own face
                GlassSegments(selection: $agentFont, options: Appearance.AgentFont.allCases) { option in
                    Text(option.label).font(.system(.subheadline, design: option.design, weight: .medium))
                }
                .accessibilityIdentifier("appearanceAgentFont")
            } header: { Text("Agent's font") } footer: {
                // how a reply reads, in the face picked
                Text("How your agent's replies will read.")
                    .font(agentFont.body).fontDesign(agentFont.design).padding(.top, 6)
            }
            Section("Your bubbles") {
                VStack(alignment: .trailing, spacing: 14) {
                    // each colour a swatch; the one picked ringed
                    HStack(spacing: 0) {
                        ForEach(Appearance.Bubble.allCases) { option in
                            Button { withAnimation(.snappy(duration: 0.25)) { bubble = option } } label: {
                                Circle().fill(option.fill).frame(width: 30, height: 30)
                                    .overlay { if option == .standard { Circle().strokeBorder(.secondary.opacity(0.4), lineWidth: 0.5) } }
                                    .padding(4)
                                    .overlay { if option == bubble { Circle().strokeBorder(Color(.label), lineWidth: 2) } }
                                    .frame(maxWidth: .infinity, minHeight: 44).contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                            .accessibilityLabel(option.label)
                            .accessibilityAddTraits(option == bubble ? .isSelected : [])
                            .accessibilityIdentifier("bubble-\(option.id)")
                        }
                    }
                    .sensoryFeedback(.selection, trigger: bubble)
                    // how one of theirs will look
                    Text("This is \(bubble.named) chat bubble")
                        .foregroundStyle(bubble.text).padding(.horizontal, 14).padding(.vertical, 10)
                        .bubbleGlass(bubble)
                        .contentTransition(.opacity)
                }
                .padding(.vertical, 6)
            }
            Section {
                GlassSegments(selection: $sidebarChats, options: Appearance.SidebarChats.allCases) { option in
                    Label(option.label, systemImage: option.icon)
                }
                .accessibilityIdentifier("appearanceSidebarChats")
            } header: { Text("Sidebar chats") } footer: { Text(sidebarChats.note) }
        }
        .scrollContentBackground(.hidden).background(FragmentStyle.background)
        .navigationTitle("Appearance").navigationBarTitleDisplayMode(.inline)
    }
}

extension View {
    /// A person's bubble: its colour, with a soft sheen across its top and a
    /// fine rim lit from above, so it reads as a little glassy. Drawn, not the
    /// system's glass, which would be heavy in a long chat's rows.
    func bubbleGlass(_ bubble: Appearance.Bubble) -> some View {
        background {
            let shape = RoundedRectangle(cornerRadius: 20)
            shape.fill(bubble.fill)
                .overlay {
                    shape.fill(LinearGradient(colors: [.white.opacity(0.22), .white.opacity(0.05), .clear],
                                              startPoint: .top, endPoint: .center))
                }
                .overlay {
                    shape.strokeBorder(LinearGradient(colors: [.white.opacity(0.4), .white.opacity(0.06), .white.opacity(0.14)],
                                                      startPoint: .top, endPoint: .bottom), lineWidth: 0.75)
                }
        }
    }
}

/// A segmented control in glass, taller than the system's: a pill under the
/// option picked, sliding to the one tapped. Its own, as the system's can't
/// show an icon beside a word, or each word in its own face.
struct GlassSegments<Option: Hashable & Identifiable, Content: View>: View {
    @Binding var selection: Option
    let options: [Option]
    @ViewBuilder let label: (Option) -> Content
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Namespace private var pill
    var body: some View {
        HStack(spacing: 0) {
            ForEach(options) { option in
                let picked = option == selection
                Button {
                    withAnimation(reduceMotion ? nil : .snappy(duration: 0.25)) { selection = option }
                } label: {
                    label(option)
                        .font(.subheadline.weight(.medium)).lineLimit(1).minimumScaleFactor(0.8)
                        // the one picked, plain to see: reversed out of a solid pill
                        .foregroundStyle(picked ? Color(.systemBackground) : Color.primary)
                        .frame(maxWidth: .infinity, minHeight: 44)
                        .background {
                            if picked {
                                Capsule().fill(Color(.label))
                                    .shadow(color: .black.opacity(0.18), radius: 4, y: 2)
                                    .matchedGeometryEffect(id: "pill", in: pill)
                            }
                        }
                        .contentShape(.capsule)
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(picked ? .isSelected : [])
            }
        }
        .padding(4)
        .glassEffect(.regular, in: .capsule)
        .sensoryFeedback(.selection, trigger: selection)
        .listRowBackground(Color.clear)
        .listRowInsets(EdgeInsets(top: 4, leading: 0, bottom: 4, trailing: 0))
    }
}

struct SettingsView: View {
    let library: Library
    let api: FragmentAPI
    var connect: () -> Void = {}
    let open: (FragmentSummary) -> Void
    /// Opens the notices (Home has them in its band; here, a row).
    var showNotices: () -> Void = {}
    var body: some View {
        List {
            Section {
                HStack(spacing: 14) {
                    Image(systemName: "circle.hexagongrid.fill").font(.title).foregroundStyle(FragmentStyle.lilac)
                    VStack(alignment: .leading, spacing: 4) { Text("Finite.Computer").font(.headline); Text("A computer of your own.").font(.subheadline).foregroundStyle(.secondary) }
                }.padding(.vertical, 8)
            }
            Section {
                // the notices: how many, on a red badge, as iOS Settings has a
                // waiting update, a tap opening them all; none, a quiet page
                TimelineView(.periodic(from: .now, by: 15)) { context in
                    let count = library.noticeCount(at: Int64(context.date.timeIntervalSince1970 * 1000))
                    if count > 0 {
                        Button(action: showNotices) {
                            HStack {
                                Label("Notices", systemImage: "bell").padding(.vertical, 4)
                                Spacer()
                                Text("\(count)").font(.subheadline.weight(.semibold)).monospacedDigit().foregroundStyle(.white)
                                    .padding(.horizontal, 7).frame(minWidth: 24, minHeight: 24)
                                    .background(Capsule().fill(.red))
                                Image(systemName: "chevron.right").font(.footnote.weight(.semibold)).foregroundStyle(.tertiary)
                            }
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityValue("\(count)").accessibilityIdentifier("noticesRow")
                    } else {
                        NavigationLink { NoticesEmpty() } label: {
                            Label("Notices", systemImage: "bell").padding(.vertical, 4)
                        }.accessibilityIdentifier("noticesRow")
                    }
                }
                NavigationLink { AppManagementList(library: library, api: api) } label: {
                    Label("Apps", systemImage: "app.badge").padding(.vertical, 4)
                }.accessibilityIdentifier("settings-Apps")
                ForEach(SettingsSection.allCases) { section in
                    NavigationLink { SettingsDetail(section: section, library: library, api: api, open: open) } label: {
                        Label(section.rawValue, systemImage: section.icon).padding(.vertical, 4)
                    }.accessibilityIdentifier("settings-\(section.id)")
                }
                NavigationLink { AppearanceSettings() } label: {
                    Label("Appearance", systemImage: "circle.lefthalf.filled").padding(.vertical, 4)
                }.accessibilityIdentifier("settings-Appearance")
            }
            Section {
                Button("Account connection", systemImage: "person.crop.circle.badge.checkmark", action: connect).accessibilityIdentifier("accountConnection")
                NavigationLink("Open-source notices") {
                    ScrollView {
                        Text(thirdPartyNotices).font(.footnote).textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading).padding()
                    }.navigationTitle("Open-source notices")
                }
                LabeledContent("Version", value: "0.3")
            } footer: { Text("Connected to " + api.baseURL.absoluteString) }
        }.scrollContentBackground(.hidden).background(FragmentStyle.background)
    }
    private var thirdPartyNotices: String {
        guard let url = Bundle.main.url(forResource: "ThirdPartyNotices", withExtension: "txt"),
              let text = try? String(contentsOf: url, encoding: .utf8) else { return "Notices could not be loaded." }
        return text
    }

}

private struct SettingsDetail: View {
    let section: SettingsSection
    let library: Library
    let api: FragmentAPI
    let open: (FragmentSummary) -> Void
    @State private var value: JSONValue = .null
    @State private var loading = false
    @State private var error: String?
    @State private var orgApps: OrgApps?
    @State private var confirmRestart = false
    @State private var notificationStatus = "Not enabled"
    @State private var exports: ExportModel
    init(section: SettingsSection, library: Library, api: FragmentAPI, open: @escaping (FragmentSummary) -> Void) {
        self.section = section; self.library = library; self.api = api; self.open = open
        _exports = State(initialValue: ExportModel(api: api))
    }
    var body: some View {
        Form {
            if loading { ProgressView("Loading…") }
            if let error { Section { Text(error).foregroundStyle(.secondary); Button("Try again") { Task { await load() } } } }
            fields
        }
        .navigationTitle(section == .developer ? "Build with an agent" : section.rawValue).navigationBarTitleDisplayMode(.inline)
        .task { await load() }
        .refreshable { await load() }
        .confirmationDialog("Restart your computer?", isPresented: $confirmRestart, titleVisibility: .visible) {
            Button("Restart computer", role: .destructive) { Task { await restart() } }
        } message: { Text("Saves your computer if it can, then starts it fresh. Anything its agents are doing stops.") }
    }
    @ViewBuilder private var fields: some View {
        switch section {
        case .account:
            Section("Account") {
                LabeledContent("Email", value: value["email"].string ?? "Not connected")
                LabeledContent("Identity", value: value["id"].string ?? "—").font(.caption).textSelection(.enabled)
            }
            Section {
                Text("This iPhone uses its own approved device key. Manage or disconnect it from Account connection in Settings.").foregroundStyle(.secondary)
            }
            Section { Link("Privacy", destination: URL(string: "https://finite.chat/privacy")!); Link("Terms", destination: URL(string: "https://finite.chat/terms")!) }
        case .billing:
            Section("Your seat") {
                LabeledContent("Plan", value: value["seat"]["kind"].string ?? "No seat")
                LabeledContent("Organization", value: value["seat"]["org"]["name"].string ?? value["org"]["name"].string ?? "—")
                Text("Manage purchases and subscriptions on your Finite website.").font(.footnote).foregroundStyle(.secondary)
            }
            if let orgApps, !orgApps.apps.isEmpty {
                Section("\(orgApps.org.name)’s apps") {
                    ForEach(orgApps.apps) { app in
                        NavigationLink(app.displayTitle) { AppSettingsView(fragment: app, library: library, api: api) }
                    }
                }
            }
        case .computer:
            if let computer = computer {
                Section("Your computer") {
                    LabeledContent("State", value: ComputerPhase.said(computer["phase"].string))
                    LabeledContent("Version", value: computer["version"].string ?? "—")
                    Button("Restart computer", systemImage: "arrow.clockwise") { confirmRestart = true }
                }
            } else if !loading { ContentUnavailableView("No computer", systemImage: "desktopcomputer", description: Text("Your computer will appear here when connected.")) }
        case .agents:
            ForEach(library.agents) { agent in
                Section {
                    HStack { AgentAvatar(agent: agent); Text(agent.displayTitle).font(.headline) }
                    Button("Start a new chat", systemImage: "square.and.pencil") { library.selectedAgent = agent.name; openLauncher() }
                    LabeledContent("Chats", value: String(library.chats.filter { ($0.agents ?? []).contains(library.identities[agent.name] ?? "") }.count))
                }
            }
        case .skills:
            Section {
                Text("What your agents know how to do, kept in one place.")
                if let skills = library.fragments.first(where: { $0.kind == "skills" || $0.name == "skills" }) { Button("Open skills", systemImage: "sparkles") { open(skills) } }
                else { Text("No skills library is connected.").foregroundStyle(.secondary) }
            }
        case .connections:
            ForEach(Array(value["providers"].array.enumerated()), id: \.offset) { _, provider in
                Section(provider["provider"].string ?? "Connection") {
                    LabeledContent("Status", value: (provider["state"].string ?? "Not connected").replacingOccurrences(of: "_", with: " ").capitalized)
                    if let account = provider["account"].string { LabeledContent("Account", value: account) }
                    if let note = provider["note"].string { Text(note).font(.footnote).foregroundStyle(.secondary) }
                }
            }
            Section { Text("Connect and authorize providers on the web. Credentials stay on your computer’s connection service.").font(.footnote).foregroundStyle(.secondary) }
        case .developer:
            Section("Build with Claude Code or Codex") {
                Text("Paste this into your coding agent and finish the sentence.")
                Text(prompt).font(.callout.monospaced()).textSelection(.enabled)
                ShareLink(item: prompt) { Label("Share prompt", systemImage: "square.and.arrow.up") }
                Button("Copy prompt", systemImage: "doc.on.doc") { UIPasteboard.general.string = prompt }
            }
        case .data:
            ExportSection(model: exports)
        case .device:
            Section("Notifications") {
                LabeledContent("Reply notifications", value: notificationStatus)
                Button("Enable notifications", systemImage: "bell") { Task { await notifications() } }
                Text("Notification delivery while the app is closed is not connected yet.").font(.footnote).foregroundStyle(.secondary)
            }
        }
    }
    private var computer: JSONValue? { value["computer"].string == nil ? value["computers"].array.first : value }
    private var prompt: String { "Read \(api.url("llms.txt").absoluteString) and help me build: " }
    private func openLauncher() { open(FragmentSummary(name: "__launcher", kind: "launcher")) }
    private func load() async {
        loading = true; error = nil; defer { loading = false }
        let path: String
        switch section {
        case .account: path = "api/identities/me"
        case .billing: path = "api/seat"
        case .computer: path = "api/computers"
        case .connections: path = "api/connections"
        // the Form's pull to refresh asks the export again too
        case .data: return await exports.refresh()
        default: return
        }
        do {
            value = try await api.request(path)
            orgApps = section == .billing && value["admin"] == .bool(true) ? try await api.request("api/org/apps") : nil
        } catch { self.error = error.localizedDescription }
    }
    private func restart() async {
        guard let computer, let id = computer["computer"].string else { return }
        do { value = try await api.request("api/computers/\(id)/restart", method: "POST", body: .object(["generation": computer["generation"]])) }
        catch { self.error = error.localizedDescription }
    }
    private func notifications() async {
        do { let granted = try await UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound, .badge]); notificationStatus = granted ? "Allowed" : "Disabled in iOS Settings" }
        catch { self.error = error.localizedDescription }
    }
}

/// The person's export (docs/api.md, Export) as the web's Settings shows it
/// (cell/shell/exports.js): made on the platform, followed while it builds,
/// downloaded with this iPhone's own signature into a file of its own and
/// shared from there, and made again at any time.
private struct ExportSection: View {
    let model: ExportModel
    var body: some View {
        Section("Export") {
            Text("Download your fragments, messages, app data, and your computer’s newest save.")
            LabeledContent("Status", value: model.export?.said ?? "No export yet")
            if let export = model.export, export.state == "ready", export.download != nil {
                if let file = model.file { ShareLink(item: file) { Label("Share export", systemImage: "square.and.arrow.up") } }
                else { Button("Download export", systemImage: "arrow.down.circle") { Task { await model.download() } }.disabled(model.busy).accessibilityIdentifier("downloadExport") }
            }
            Button(model.startLabel, systemImage: "square.and.arrow.down") { Task { await model.start() } }
                .disabled(model.busy || model.export?.state == "building").accessibilityIdentifier("startExport")
            if model.busy { ProgressView() }
            if let error = model.error { Text(error).font(.footnote).foregroundStyle(.secondary) }
        }
        // its first read is the Form's (SettingsDetail `load`), as is a pull to refresh
        .task(id: model.export?.state == "building") { await model.follow() }
    }
}

/// A computer's `phase` (`ComputerView`, docs/api.md), as Settings says it.
enum ComputerPhase {
    static func said(_ phase: String?) -> String {
        switch phase {
        case "asleep": "Asleep"
        case "starting": "Starting"
        case "awake": "Awake"
        case "sleeping": "Going to sleep"
        case "wont_wake": "Won’t wake"
        default: "—"
        }
    }
}
