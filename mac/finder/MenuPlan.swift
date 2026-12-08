// What the right-click menu shows for a selection. Kept apart from Finder so
// it can be tested on its own (see MenuPlanTests.swift).
import Foundation

struct Target: Decodable, Equatable {
    let id: String
    let label: String
}

struct ExtInfo: Decodable {
    let kind: String
    let targets: [Target]
    let compress: Bool
}

/// One of the image tools. Tools that share a `group` sit in one submenu;
/// tools that need a choice first (`opensApp`) open the app window.
struct Tool: Decodable, Equatable {
    let id: String
    let label: String
    let group: String?
    let opensApp: Bool
    /// Part of the AI add-on: left out of the menu until it has been added.
    let ai: Bool?
}

/// Whether the AI tools have been added. The app keeps that in a two-line
/// text file in its Application Support folder: "on" or "off", then the
/// folder the models are in.
enum AddonState {
    static func isOn(_ text: String) -> Bool {
        let first = text.split(omittingEmptySubsequences: false, whereSeparator: \.isNewline).first.map(String.init) ?? ""
        return first.trimmingCharacters(in: CharacterSet.whitespaces.union(CharacterSet(charactersIn: "\u{feff}"))) == "on"
    }

    static func file(home: String) -> URL {
        URL(fileURLWithPath: home).appendingPathComponent("Library/Application Support/RightClick Convert/ai-tools.txt")
    }
}

/// `menu.json`, written at build time by `rcc-cli --menu-catalog`, so the Mac
/// menu offers exactly what the converter can do.
struct Catalog: Decodable {
    let exts: [String: ExtInfo]
    let kinds: [String: [Target]]
    let tools: [Tool]?
    /// The entry that opens the app to add the AI tools.
    let addAi: Tool?
    let toolExts: [String]?

    static func load(from url: URL) -> Catalog? {
        guard let data = try? Data(contentsOf: url) else { return nil }
        return try? JSONDecoder().decode(Catalog.self, from: data)
    }
}

/// One entry of the menu. `args` is what the app is started with, before the
/// file paths.
indirect enum Entry: Equatable {
    case item(title: String, args: [String])
    case submenu(title: String, icon: String, entries: [Entry])
    case separator
}

enum MenuPlan {
    /// `aiTools`: the AI add-on has been added. Without it the menu has the
    /// tools that need nothing extra, and one entry to get the rest.
    static func build(paths: [String], isDirectory: (String) -> Bool, catalog: Catalog, aiTools: Bool = true) -> [Entry] {
        guard !paths.isEmpty else { return [] }

        // Folders: one entry that opens the app with them.
        if paths.contains(where: isDirectory) {
            return [.item(title: "RightClick Convert\u{2026}", args: ["--open"])]
        }

        let exts = paths.map { (URL(fileURLWithPath: $0).pathExtension).lowercased() }
        let infos = exts.map { catalog.exts[$0] }
        let known = infos.compactMap { $0 }
        guard !known.isEmpty else { return [] }

        var entries: [Entry] = []
        let kinds = Set(known.map(\.kind))
        let sameKind = kinds.count == 1 && known.count == infos.count

        if sameKind, let kind = kinds.first {
            let uniqueExts = Set(exts)
            let targets = uniqueExts.count == 1 ? known[0].targets : (catalog.kinds[kind] ?? [])
            var convert: [Entry] = targets.map { .item(title: $0.label, args: ["--quick", $0.id]) }
            if paths.count > 1, let combine = combineLabel(kind) {
                convert.append(.separator)
                convert.append(.item(title: combine, args: ["--quick", "combine"]))
            }
            convert.append(.separator)
            convert.append(.item(title: "More options\u{2026}", args: ["--open"]))
            entries.append(.submenu(title: "Convert", icon: "convert", entries: convert))
        } else {
            // A mix of kinds: the app sorts it out.
            entries.append(.item(title: "Convert with RightClick Convert\u{2026}", args: ["--open"]))
        }

        if known.contains(where: \.compress) {
            entries.append(.submenu(title: "Compress", icon: "compress", entries: [
                .item(title: "Light", args: ["--quick", "compress-light"]),
                .item(title: "Balanced", args: ["--quick", "compress"]),
                .item(title: "Max", args: ["--quick", "compress-max"]),
                .separator,
                .item(title: "To a specific size\u{2026}", args: ["--open", "--target-size"]),
            ]))
        }

        // Image tools work on pictures only, so a mixed selection gets none.
        let toolExts = Set(catalog.toolExts ?? [])
        if let tools = catalog.tools, !tools.isEmpty, exts.allSatisfy(toolExts.contains) {
            var list = toolEntries(aiTools ? tools : tools.filter { $0.ai != true })
            if !aiTools, let add = catalog.addAi {
                list.append(.separator)
                list.append(toolItem(add))
            }
            entries.append(.submenu(title: "Image Tools", icon: "tools", entries: list))
        }
        return entries
    }

    /// The tools in the catalog's order: a submenu for each group, the rest
    /// directly in the menu.
    static func toolEntries(_ tools: [Tool]) -> [Entry] {
        var entries: [Entry] = []
        var done: Set<String> = []
        for tool in tools {
            guard let group = tool.group else {
                entries.append(toolItem(tool))
                continue
            }
            if done.insert(group).inserted {
                let members = tools.filter { $0.group == group }
                entries.append(.submenu(title: group, icon: "", entries: members.map(toolItem)))
            }
        }
        return entries
    }

    static func toolItem(_ tool: Tool) -> Entry {
        .item(title: tool.label, args: tool.opensApp ? ["--open", "--tool", tool.id] : ["--quick", tool.id])
    }

    static func combineLabel(_ kind: String) -> String? {
        switch kind {
        case "image": return "Combine into one PDF"
        case "pdf": return "Merge into one PDF"
        case "audio": return "Join into one track"
        default: return nil
        }
    }

    /// The link that hands a click over to the app:
    /// `rightclickconvert://run?a=--quick&a=jpg&a=--&a=/path/one`.
    /// Every value is fully percent-encoded so that "+", "&" and "=" in file
    /// names survive.
    static func link(args: [String], paths: [String]) -> URL? {
        var allowed = CharacterSet.alphanumerics
        allowed.insert(charactersIn: "-._~/")
        let query = (args + ["--"] + paths)
            .map { "a=" + ($0.addingPercentEncoding(withAllowedCharacters: allowed) ?? "") }
            .joined(separator: "&")
        return URL(string: "rightclickconvert://run?" + query)
    }
}
