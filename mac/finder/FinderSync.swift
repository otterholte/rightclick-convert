// The Finder side of RightClick Convert: adds "Convert ›", "Compress ›" and
// "Image Tools ›" to the right-click menu. A click opens a rightclickconvert:// link, which the
// app (outside the extension's sandbox) turns into the actual conversion.
import Cocoa
import FinderSync

class FinderSync: FIFinderSync {
    private let catalog: Catalog?
    /// What each menu item does, by tag. Finder copies the menu before showing
    /// it, so the tag is the one thing that reliably comes back on a click.
    private var actions: [Int: [String]] = [:]

    override init() {
        catalog = Bundle.main.url(forResource: "menu", withExtension: "json").flatMap(Catalog.load)
        super.init()
        // Every folder, so the menu is there wherever you right-click.
        FIFinderSyncController.default().directoryURLs = [URL(fileURLWithPath: "/")]
    }

    override func menu(for menuKind: FIMenuKind) -> NSMenu? {
        guard menuKind == .contextualMenuForItems, let catalog else { return nil }
        let urls = FIFinderSyncController.default().selectedItemURLs() ?? []
        let paths = urls.map(\.path)
        let entries = MenuPlan.build(paths: paths, isDirectory: { path in
            var dir: ObjCBool = false
            return FileManager.default.fileExists(atPath: path, isDirectory: &dir) && dir.boolValue
        }, catalog: catalog)
        guard !entries.isEmpty else { return nil }
        actions = [:]
        let menu = NSMenu(title: "")
        for entry in entries {
            add(entry, to: menu)
        }
        return menu
    }

    private func add(_ entry: Entry, to menu: NSMenu) {
        switch entry {
        case .separator:
            menu.addItem(.separator())
        case let .item(title, args):
            let item = NSMenuItem(title: title, action: #selector(run(_:)), keyEquivalent: "")
            item.target = self
            item.tag = actions.count + 1
            actions[item.tag] = args
            menu.addItem(item)
        case let .submenu(title, icon, entries):
            let item = NSMenuItem(title: title, action: nil, keyEquivalent: "")
            if !icon.isEmpty {
                item.image = Bundle.main.image(forResource: icon)
            }
            let sub = NSMenu(title: title)
            for e in entries {
                add(e, to: sub)
            }
            item.submenu = sub
            menu.addItem(item)
        }
    }

    @objc func run(_ sender: NSMenuItem) {
        guard let args = actions[sender.tag] else { return }
        let paths = (FIFinderSyncController.default().selectedItemURLs() ?? []).map(\.path)
        guard !paths.isEmpty, let link = MenuPlan.link(args: args, paths: paths) else { return }
        NSWorkspace.shared.open(link)
    }
}
