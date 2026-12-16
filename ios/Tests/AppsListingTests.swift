import Foundation
import Testing
@testable import Fragment

/// Your Apps' sort and filters (`AppsListing`), and what this iPhone keeps
/// of it for an account (`AppsKept`): its sort, and its opens for Recently Opened.
@MainActor
struct AppsListingTests {
    private static func app(_ name: String, _ title: String? = nil, kind: String = "app", role: String = "owner",
                            archived: Bool? = nil, dock: Bool? = nil, preview: String? = nil) -> FragmentSummary {
        FragmentSummary(name: name, kind: kind, title: title, preview: preview, archived: archived, dock: dock, role: role)
    }
    private static let todo = app("todo--a1", "Todo")
    private static let notes = app("notes--b2", "notes")
    private static let recipes = app("recipes--c3", "Recipes", kind: "brain")
    private static let budget = app("budget--d4", "Budget", role: "editor")
    private static let menu = app("menu--e5", "Menu", role: "viewer")
    private static let hidden = app("old--f6", "Old", dock: false)
    private static let archived = app("gone--g7", "Gone", archived: true, dock: false)
    private static let all = [todo, notes, recipes, budget, menu, hidden, archived]
    private static func names(_ rows: [FragmentSummary]) -> [String] { rows.map(\.name) }

    /// Untouched, it is the list as Your Apps showed it before: the docked,
    /// unarchived ones, in the list's order, with nothing narrowed.
    @Test func byDefaultItShowsTheDockInTheListsOrder() {
        let shown = AppsListing().shown(Self.all, sort: .list, opened: [:], query: "")
        #expect(Self.names(shown.rows) == ["todo--a1", "notes--b2", "recipes--c3", "budget--d4", "menu--e5"])
        #expect(!shown.changed)
    }

    /// By name, as Finder sorts: case and numbers as a person reads them, a
    /// row with no title by its name.
    @Test func byNameIsAsAPersonReadsTitles() {
        let rows = [Self.app("b--1", "App 10"), Self.app("c--2", "app 2"), Self.app("a--3")]
        let shown = AppsListing().shown(rows, sort: .name, opened: [:], query: "")
        #expect(Self.names(shown.rows) == ["a--3", "c--2", "b--1"])
    }

    /// Recently opened: the newest this phone opened first, then the ones
    /// it never opened, in the list's order.
    @Test func recentlyOpenedPutsTheNewestOpenFirst() {
        let opened: [String: Int64] = ["budget--d4": 300, "notes--b2": 500]
        let shown = AppsListing().shown(Self.all, sort: .opened, opened: opened, query: "")
        #expect(Self.names(shown.rows) == ["notes--b2", "budget--d4", "todo--a1", "recipes--c3", "menu--e5"])
    }

    /// Whose, as the web's Apps page tabs split them, and on Shared with Me
    /// what they may do there.
    @Test func ownerAndAccessFiltersFollowTheirRole() {
        var listing = AppsListing()
        listing.owner = .mine
        #expect(Self.names(listing.shown(Self.all, sort: .list, opened: [:], query: "").rows) == ["todo--a1", "notes--b2", "recipes--c3"])
        listing.owner = .shared
        let shared = listing.shown(Self.all, sort: .list, opened: [:], query: "")
        #expect(Self.names(shared.rows) == ["budget--d4", "menu--e5"] && shared.owners && shared.changed)
        listing.access = .edit
        #expect(Self.names(listing.shown(Self.all, sort: .list, opened: [:], query: "").rows) == ["budget--d4"])
        listing.access = .view
        #expect(Self.names(listing.shown(Self.all, sort: .list, opened: [:], query: "").rows) == ["menu--e5"])
        // what they may do counts on Shared with Me alone
        listing.owner = .mine
        #expect(Self.names(listing.shown(Self.all, sort: .list, opened: [:], query: "").rows) == ["todo--a1", "notes--b2", "recipes--c3"])
    }

    /// With nothing shared with them there is nothing to split: no owner
    /// filter offered, every row, whatever was chosen before.
    @Test func withNothingSharedTheOwnerFilterIsNotOffered() {
        var listing = AppsListing()
        listing.owner = .shared
        let shown = listing.shown([Self.todo, Self.notes], sort: .list, opened: [:], query: "")
        #expect(Self.names(shown.rows) == ["todo--a1", "notes--b2"])
        #expect(!shown.owners && !shown.changed)
    }

    /// Apps or brains, offered only when both are there.
    @Test func theKindFilterIsOfferedWhenBothKindsAreThere() {
        var listing = AppsListing()
        listing.kind = .brains
        let brains = listing.shown(Self.all, sort: .list, opened: [:], query: "")
        #expect(Self.names(brains.rows) == ["recipes--c3"] && brains.kinds && brains.changed)
        listing.kind = .apps
        #expect(!listing.shown(Self.all, sort: .list, opened: [:], query: "").rows.contains { $0.kind == "brain" })
        let onlyApps = listing.shown([Self.todo, Self.notes], sort: .list, opened: [:], query: "")
        #expect(Self.names(onlyApps.rows) == ["todo--a1", "notes--b2"] && !onlyApps.kinds && !onlyApps.changed)
        // a brain archived is one only Show Archived reaches
        let shelved = Self.app("old-brain--i9", "Old brain", kind: "brain", archived: true)
        #expect(!AppsListing().shown([Self.todo, shelved], sort: .list, opened: [:], query: "").kinds)
        var withArchived = AppsListing()
        withArchived.archived = true
        #expect(withArchived.shown([Self.todo, shelved], sort: .list, opened: [:], query: "").kinds)
    }

    /// Hidden and archived ones show when asked for: an archived one by
    /// Show Archived alone, hidden or not.
    @Test func hiddenAndArchivedShowWhenAskedFor() {
        var listing = AppsListing()
        listing.hidden = true
        let withHidden = listing.shown(Self.all, sort: .list, opened: [:], query: "")
        #expect(Self.names(withHidden.rows).contains("old--f6") && !Self.names(withHidden.rows).contains("gone--g7") && withHidden.changed)
        listing.hidden = false
        listing.archived = true
        let withArchived = listing.shown(Self.all, sort: .list, opened: [:], query: "")
        #expect(Self.names(withArchived.rows).contains("gone--g7") && !Self.names(withArchived.rows).contains("old--f6"))
    }

    /// The search still asks for every word in a title or a preview, and
    /// filters and sort hold under it.
    @Test func theSearchNarrowsWhatTheFiltersShow() {
        var listing = AppsListing()
        listing.archived = true
        let rows = Self.all + [Self.app("todo2--h8", "Work todo", preview: "Tasks for work")]
        #expect(Self.names(listing.shown(rows, sort: .name, opened: [:], query: "todo").rows) == ["todo--a1", "todo2--h8"])
        #expect(Self.names(listing.shown(rows, sort: .list, opened: [:], query: "work tasks").rows) == ["todo2--h8"])
        #expect(Self.names(listing.shown(rows, sort: .list, opened: [:], query: "gone").rows) == ["gone--g7"])
    }

    /// The phone keeps the newest `keptMax` opens, dropping the oldest.
    @Test func opensKeptAreBounded() {
        var kept = AppsKept()
        for i in 0..<(AppsKept.keptMax + 5) { kept = kept.recording("app-\(i)", at: Int64(i + 1)) }
        #expect(kept.opened.count == AppsKept.keptMax)
        #expect(kept.opened["app-0"] == nil && kept.opened["app-4"] == nil && kept.opened["app-5"] == 6)
        #expect(kept.recording("app-5", at: 900).opened["app-5"] == 900)
    }

    /// Two windows (an iPad's), each with a library of its own, keep both
    /// their opens and the sort chosen last: each change is made to what
    /// the phone holds, and Your Apps reads it again as it shows.
    @Test func twoWindowsKeepEachOthersOpens() throws {
        let api = FragmentAPI(baseURL: URL(string: "https://apps-\(UUID().uuidString.lowercased()).example")!, identity: try DeviceIdentity())
        defer { try? ChatDraftStore.removeAccount(api: api) }
        let one = Library(), two = Library()
        one.readAppsKept(api); two.readAppsKept(api)
        one.opened(Self.todo, api: api, at: Date(timeIntervalSince1970: 10))
        two.opened(Self.notes, api: api, at: Date(timeIntervalSince1970: 20))
        one.sort(.name, api: api)
        #expect(one.appsKept == AppsKept(sort: .name, opened: ["todo--a1": 10_000, "notes--b2": 20_000]))
        two.readAppsKept(api)
        #expect(two.appsKept == one.appsKept)
    }

    /// An app opened is remembered for its account on this phone across a
    /// relaunch (a new library), never for a chat, and goes with the account.
    @Test func anOpenIsRememberedForItsAccountAlone() throws {
        let api = FragmentAPI(baseURL: URL(string: "https://apps-\(UUID().uuidString.lowercased()).example")!, identity: try DeviceIdentity())
        defer { try? ChatDraftStore.removeAccount(api: api) }
        let library = Library()
        library.opened(Self.todo, api: api, at: Date(timeIntervalSince1970: 10))
        library.opened(FragmentSummary(name: "talk--c1", kind: "chat"), api: api, at: Date(timeIntervalSince1970: 11))
        library.opened(AppsLibraryView.addApp, api: api, at: Date(timeIntervalSince1970: 12))
        #expect(library.appsKept.opened == ["todo--a1": 10_000])
        let relaunched = Library()
        relaunched.readAppsKept(api)
        #expect(relaunched.appsKept.opened == ["todo--a1": 10_000])
        let other = FragmentAPI(baseURL: api.baseURL, identity: try DeviceIdentity())
        defer { try? ChatDraftStore.removeAccount(api: other) }
        let theirs = Library()
        theirs.readAppsKept(other)
        #expect(theirs.appsKept.opened.isEmpty)
        try ChatDraftStore.removeAccount(api: api)
        let after = Library()
        after.readAppsKept(api)
        #expect(after.appsKept.opened.isEmpty)
    }

    /// The sort chosen is kept for its account across a relaunch, and a sort
    /// this version doesn't know reads as the list's order, its opens kept.
    @Test func theSortChosenIsKeptForItsAccount() throws {
        let api = FragmentAPI(baseURL: URL(string: "https://apps-\(UUID().uuidString.lowercased()).example")!, identity: try DeviceIdentity())
        defer { try? ChatDraftStore.removeAccount(api: api) }
        let library = Library()
        #expect(library.appsKept.sort == .list)
        library.sort(.opened, api: api)
        library.opened(Self.todo, api: api, at: Date(timeIntervalSince1970: 10))
        let relaunched = Library()
        relaunched.readAppsKept(api)
        #expect(relaunched.appsKept.sort == .opened && relaunched.appsKept.opened == ["todo--a1": 10_000])
        let store = try AppsKeptStore(api: api)
        try Data(#"{"version":1,"sort":"newest","opened":{"todo--a1":5}}"#.utf8).write(to: store.file)
        #expect(store.load() == AppsKept(sort: .list, opened: ["todo--a1": 5]))
    }

    /// A saved file that is not one (not JSON, too big) is removed, and
    /// reads as nothing opened: Your Apps always shows. A newer build's
    /// (a version past 1) reads as nothing too, but is left as it is: an
    /// open or a sort here never writes over it, so that build still has it.
    @Test func anUnreadableFileReadsAsNothingOpened() throws {
        let root = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: root) }
        let api = FragmentAPI(baseURL: URL(string: "https://finite.example")!, identity: try DeviceIdentity())
        let store = try AppsKeptStore(api: api, root: root)
        try store.save(AppsKept().recording("todo--a1", at: 5))
        #expect(store.load().opened == ["todo--a1": 5])
        try Data("not json".utf8).write(to: store.file)
        #expect(store.load() == AppsKept())
        #expect(!FileManager.default.fileExists(atPath: store.file.path))
        try Data(count: AppsKeptStore.fileMax + 1).write(to: store.file)
        #expect(store.load() == AppsKept())
        #expect(!FileManager.default.fileExists(atPath: store.file.path))
        let newer = Data(#"{"version":2,"opened":{"todo--a1":5},"pinned":["todo--a1"]}"#.utf8)
        try newer.write(to: store.file)
        #expect(store.load() == AppsKept())
        try store.save(AppsKept().recording("notes--b2", at: 6))
        #expect(try Data(contentsOf: store.file) == newer, "a newer build's file, left as it is")
    }
}
