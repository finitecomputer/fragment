import Foundation

/// How Your Apps orders what it shows: the list's own order, by name, or
/// newest opened on this iPhone first (`AppsKept`), as no list row says
/// when an app was last used.
enum AppsSort: String, CaseIterable, Identifiable, Codable, Sendable {
    case list, name, opened
    var id: Self { self }
    var title: String {
        switch self {
        case .list: "Default"
        case .name: "Name"
        case .opened: "Recently Opened"
        }
    }
}

/// Whose apps Your Apps shows, as the web's Apps page tabs split them
/// (cell/shell/apps-page.js `TABS`): by whether they own it.
enum AppsOwner: String, CaseIterable, Identifiable, Sendable {
    case anyone, mine, shared
    var id: Self { self }
    var title: String {
        switch self {
        case .anyone: "Anyone"
        case .mine: "Made by Me"
        case .shared: "Shared with Me"
        }
    }
}

/// On Shared with Me, what they may do in it (apps-page.js `ACCESS_FILTERS`).
enum AppsAccess: String, CaseIterable, Identifiable, Sendable {
    case any, edit, view
    var id: Self { self }
    var title: String {
        switch self {
        case .any: "Any Access"
        case .edit: "Can Edit"
        case .view: "Can View"
        }
    }
}

/// Apps or brains: Your Apps lists both, where the web keeps a page for each.
enum AppsKind: String, CaseIterable, Identifiable, Sendable {
    case all, apps, brains
    var id: Self { self }
    var title: String {
        switch self {
        case .all: "Apps and Brains"
        case .apps: "Apps"
        case .brains: "Brains"
        }
    }
}

/// What Your Apps shows of a listing: its rows, whether the owner and kind
/// filters are worth offering, and whether anything differs from the
/// untouched listing (the menu's icon filled, and Reset Filters).
struct AppsShown: Equatable {
    var rows: [FragmentSummary]
    var owners: Bool
    var kinds: Bool
    var changed: Bool
}

/// Your Apps' filters. A filter with nothing to split (nothing shared
/// with them; one kind alone) is not offered and narrows nothing, whatever
/// was chosen before, as the web's tabs (apps-page.js `accessView`).
struct AppsListing: Equatable, Sendable {
    var owner = AppsOwner.anyone
    var access = AppsAccess.any
    var kind = AppsKind.all
    /// Show the ones taken off the dock, and the archived (an archived one
    /// by this alone, hidden or not), each said so on its row.
    var hidden = false
    var archived = false

    /// `apps` (`Library.allApps`: archived and hidden too) as Your Apps
    /// shows them: filtered, searched for every word of `query` in a title
    /// or preview, and sorted, ties kept in the list's order.
    func shown(_ apps: [FragmentSummary], sort: AppsSort, opened: [String: Int64], query: String) -> AppsShown {
        // offered by what Show Hidden and Show Archived let through
        let reachable = apps.filter(visible)
        let owners = reachable.contains { !Self.owns($0) }
        let kinds = reachable.contains { $0.kind == "brain" } && reachable.contains { $0.kind != "brain" }
        let owner = owners ? owner : .anyone
        let kind = kinds ? kind : .all
        let words = query.split(whereSeparator: \.isWhitespace)
        let rows = reachable.enumerated().filter { _, app in
            Self.keeps(app, kind: kind) && Self.keeps(app, owner: owner, access: access)
                && words.allSatisfy { app.displayTitle.localizedStandardContains($0) || (app.preview ?? "").localizedStandardContains($0) }
        }
        let sorted = rows.sorted { a, b in
            switch Self.order(a.element, b.element, sort: sort, opened: opened) {
            case .orderedAscending: true
            case .orderedDescending: false
            case .orderedSame: a.offset < b.offset
            }
        }
        let changed = hidden || archived || owner != .anyone || kind != .all
        return AppsShown(rows: sorted.map(\.element), owners: owners, kinds: kinds, changed: changed)
    }

    private func visible(_ app: FragmentSummary) -> Bool {
        if app.archived == true { return archived }
        if app.dock == false { return hidden }
        return true
    }
    private static func owns(_ app: FragmentSummary) -> Bool { app.role == "owner" }
    private static func keeps(_ app: FragmentSummary, kind: AppsKind) -> Bool {
        switch kind {
        case .all: true
        case .apps: app.kind != "brain"
        case .brains: app.kind == "brain"
        }
    }
    private static func keeps(_ app: FragmentSummary, owner: AppsOwner, access: AppsAccess) -> Bool {
        switch owner {
        case .anyone: return true
        case .mine: return owns(app)
        case .shared:
            guard !owns(app) else { return false }
            switch access {
            case .any: return true
            case .edit: return app.role == "editor"
            case .view: return app.role != "editor"
            }
        }
    }
    /// `a` before `b` (ascending), after, or the same (the list's order).
    private static func order(_ a: FragmentSummary, _ b: FragmentSummary, sort: AppsSort, opened: [String: Int64]) -> ComparisonResult {
        switch sort {
        case .list:
            return .orderedSame
        case .name:
            return a.displayTitle.localizedStandardCompare(b.displayTitle)
        case .opened:
            let at = opened[a.name] ?? 0, bt = opened[b.name] ?? 0
            return at == bt ? .orderedSame : at > bt ? .orderedAscending : .orderedDescending
        }
    }
}

/// What this iPhone keeps of Your Apps for an account: the sort chosen, and
/// when it last opened each app (ms, by name) for Recently Opened, as no
/// list row says when an app was used; its newest `keptMax` opens kept.
struct AppsKept: Codable, Equatable, Sendable {
    var version = 1
    var sort = AppsSort.list
    var opened: [String: Int64] = [:]
    static let keptMax = 200

    init(sort: AppsSort = .list, opened: [String: Int64] = [:]) {
        self.sort = sort
        self.opened = opened
    }
    /// A sort this version doesn't know (a newer app's) reads as the list's
    /// order, the opens kept.
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        version = try c.decode(Int.self, forKey: .version)
        sort = (try? c.decode(AppsSort.self, forKey: .sort)) ?? .list
        opened = try c.decode([String: Int64].self, forKey: .opened)
    }

    /// `name` opened at `when`, the oldest dropped past `keptMax`.
    func recording(_ name: String, at when: Int64) -> AppsKept {
        precondition(!name.isEmpty, "an app opened has a name")
        var opened = opened
        opened[name] = when
        return AppsKept(sort: sort, opened: opened).fitted()
    }
    /// Within its bound: the newest `keptMax` opens.
    func fitted() -> AppsKept {
        guard opened.count > Self.keptMax else { return self }
        let newest = opened.sorted { $0.value != $1.value ? $0.value > $1.value : $0.key < $1.key }.prefix(Self.keptMax)
        let kept = AppsKept(sort: sort, opened: Dictionary(uniqueKeysWithValues: newest.map { ($0.key, $0.value) }))
        precondition(kept.opened.count == Self.keptMax)
        return kept
    }
}

/// Where `AppsKept` is kept: beside the account's drafts
/// (`ChatDraftStore.accountDirectory`), and gone with them on disconnect.
struct AppsKeptStore {
    let file: URL
    /// A saved file's size at most: `keptMax` names and times, with room.
    static let fileMax = 256 * 1024

    init(api: FragmentAPI, root: URL? = nil) throws {
        file = try ChatDraftStore.accountDirectory(api: api, root: root).appending(path: "YourApps.json")
    }
    /// What was saved, within its bound; nothing when none was, or when it
    /// can't be read now (the phone locked), kept for later. A newer build's
    /// file (a version past 1) reads as nothing kept and is left as it is,
    /// never removed or written over (`save`): that build reads it again. A
    /// file that is none (too big, not JSON) is removed and reads as nothing
    /// kept: Your Apps always shows.
    func load() -> AppsKept {
        guard let size = try? file.resourceValues(forKeys: [.fileSizeKey]).fileSize else { return AppsKept() }
        guard size <= Self.fileMax else { try? FileManager.default.removeItem(at: file); return AppsKept() }
        guard let data = try? Data(contentsOf: file) else { return AppsKept() }
        if (Self.version(of: data) ?? 0) > 1 { return AppsKept() }
        guard let saved = try? JSONDecoder().decode(AppsKept.self, from: data), saved.version == 1 else {
            try? FileManager.default.removeItem(at: file)
            return AppsKept()
        }
        return saved.fitted()
    }
    /// Not over a newer build's file, which is left as it is.
    func save(_ kept: AppsKept) throws {
        if let size = try? file.resourceValues(forKeys: [.fileSizeKey]).fileSize, size <= Self.fileMax,
           let held = try? Data(contentsOf: file), (Self.version(of: held) ?? 0) > 1 { return }
        let data = try JSONEncoder().encode(kept.fitted())
        guard data.count <= Self.fileMax else { throw APIError.server("The apps opened on this iPhone are too many to keep.") }
        let directory = file.deletingLastPathComponent()
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true, attributes: [.protectionKey: FileProtectionType.complete])
        try data.write(to: file, options: [.atomic, .completeFileProtection])
        var excluded = file
        var values = URLResourceValues(); values.isExcludedFromBackup = true
        try excluded.setResourceValues(values)
    }
    /// The version a saved file says it is, whatever else it holds.
    private static func version(of data: Data) -> Int? {
        struct Saved: Decodable { let version: Int }
        return (try? JSONDecoder().decode(Saved.self, from: data))?.version
    }
}
