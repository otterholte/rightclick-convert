// Checks the Finder menu without Finder. Built and run by mac/build.sh:
//   swiftc MenuPlan.swift MenuPlanTests.swift -o menu-tests && ./menu-tests menu.json
import Foundation

var failures = 0
func check(_ ok: Bool, _ what: String) {
    print(ok ? "  PASS  \(what)" : "  FAIL  \(what)")
    if !ok { failures += 1 }
}

func titles(_ entries: [Entry]) -> [String] {
    entries.map {
        switch $0 {
        case let .item(title, _): return title
        case let .submenu(title, _, _): return title + " >"
        case .separator: return "---"
        }
    }
}

func submenu(_ entries: [Entry], _ name: String) -> [Entry] {
    for e in entries {
        if case let .submenu(title, _, inner) = e, title == name { return inner }
    }
    return []
}

@main
struct Tests {
    static func main() {
        let catalog = Catalog.load(from: URL(fileURLWithPath: CommandLine.arguments[1]))!
        let noDirs: (String) -> Bool = { _ in false }

        let one = MenuPlan.build(paths: ["/x/IMG_0001.HEIC"], isDirectory: noDirs, catalog: catalog)
        check(titles(one) == ["Convert >"], "HEIC photo: just Convert (HEIC can't be compressed as HEIC)")
        let heicTargets = titles(submenu(one, "Convert"))
        check(heicTargets.first == "JPG", "HEIC: JPG comes first")
        check(heicTargets.last == "More options\u{2026}", "HEIC: ends with More options")
        check(!heicTargets.contains("Combine into one PDF"), "one file: no Combine")

        let jpgs = MenuPlan.build(paths: ["/x/a.jpg", "/x/b.jpg"], isDirectory: noDirs, catalog: catalog)
        check(titles(jpgs) == ["Convert >", "Compress >"], "two JPGs: Convert and Compress, both at the top")
        let jpgTargets = titles(submenu(jpgs, "Convert"))
        check(!jpgTargets.contains("JPG"), "JPG is not offered for JPGs")
        check(jpgTargets.contains("Combine into one PDF"), "two images: Combine into one PDF")
        check(titles(submenu(jpgs, "Compress")) == ["Light", "Balanced", "Max", "---", "To a specific size\u{2026}"], "Compress strengths")

        let mixed = MenuPlan.build(paths: ["/x/a.jpg", "/x/b.mp4"], isDirectory: noDirs, catalog: catalog)
        check(titles(mixed) == ["Convert with RightClick Convert\u{2026}", "Compress >"], "photo + video: open the app, Compress")

        let video = MenuPlan.build(paths: ["/x/clip.mov"], isDirectory: noDirs, catalog: catalog)
        check(titles(submenu(video, "Convert")).contains("MP4"), "MOV can become MP4")

        let pdf = MenuPlan.build(paths: ["/x/report.pdf"], isDirectory: noDirs, catalog: catalog)
        check(!titles(submenu(pdf, "Convert")).contains("Word"), "PDF to Word is not offered on a Mac")

        let word = MenuPlan.build(paths: ["/x/letter.docx"], isDirectory: noDirs, catalog: catalog)
        check(word.isEmpty, "Word files: no menu on a Mac")

        let unknown = MenuPlan.build(paths: ["/x/notes.xyz"], isDirectory: noDirs, catalog: catalog)
        check(unknown.isEmpty, "unknown files: no menu")

        let folder = MenuPlan.build(paths: ["/x/Photos"], isDirectory: { _ in true }, catalog: catalog)
        check(titles(folder) == ["RightClick Convert\u{2026}"], "a folder: open it in the app")

        let link = MenuPlan.link(args: ["--quick", "jpg"], paths: ["/Users/me/Trip & Co/a+b=c.heic"])!.absoluteString
        check(link == "rightclickconvert://run?a=--quick&a=jpg&a=--&a=/Users/me/Trip%20%26%20Co/a%2Bb%3Dc.heic", "link keeps odd file names intact")

        print(failures == 0 ? "menu tests passed" : "\(failures) menu tests failed")
        exit(failures == 0 ? 0 : 1)
    }
}
