import ApplicationServices
import Darwin
import Foundation

struct ProbeError: Error, CustomStringConvertible {
    let description: String
    init(_ description: String) { self.description = description }
}

func require(_ condition: @autoclosure () -> Bool, _ message: String) throws {
    if !condition() { throw ProbeError(message) }
}

func wait<T>(_ description: String, _ query: () -> T?) throws -> T {
    for _ in 0..<80 {
        if let result = query() { return result }
        Thread.sleep(forTimeInterval: 0.1)
    }
    throw ProbeError("Timed out waiting for \(description)")
}

func attribute(_ element: AXUIElement, _ name: String) -> CFTypeRef? {
    var value: CFTypeRef?
    return AXUIElementCopyAttributeValue(element, name as CFString, &value) == .success ? value : nil
}

func elements(_ element: AXUIElement, _ name: String) -> [AXUIElement] {
    attribute(element, name) as? [AXUIElement] ?? []
}

func actions(_ element: AXUIElement) -> [String] {
    var names: CFArray?
    _ = AXUIElementCopyActionNames(element, &names)
    return names as? [String] ?? []
}

func nodes(_ element: AXUIElement, depth: Int = 0) -> [AXUIElement] {
    if depth >= 18 { return [element] }
    return [element] + elements(element, "AXChildren").flatMap { nodes($0, depth: depth + 1) }
}

func names(_ element: AXUIElement) -> [String] {
    ["AXIdentifier", "AXTitle", "AXDescription", "AXValue"].compactMap {
        attribute(element, $0) as? String
    }
}

func named(_ name: String, role: String? = nil, in root: AXUIElement) throws -> AXUIElement {
    try wait(name) {
        nodes(root).first {
            names($0).contains(name) && (role == nil || attribute($0, "AXRole") as? String == role)
        }
    }
}

func press(_ element: AXUIElement) throws {
    let status = AXUIElementPerformAction(element, "AXPress" as CFString)
    try require(status == .success, "AXPress on \(names(element)) returned \(status.rawValue)")
}

struct Tree {
    let nodes: [String: [String: Any]]

    init?(_ profile: URL) {
        guard let data = try? Data(contentsOf: profile.appendingPathComponent("accesskit.json")),
              let tree = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any],
              let nodes = tree["nodes"] as? [String: [String: Any]], !nodes.isEmpty
        else { return nil }
        self.nodes = nodes
    }

    func matching(_ role: String, _ label: String? = nil) -> [[String: Any]] {
        nodes.values.filter { node in
            let aria = node["aria"] as? [String: Any]
            return aria?["role"] as? String == role &&
                (label == nil || aria?["label"] as? String == label)
        }
    }

    func checkIDs() throws {
        let ids = nodes.values.compactMap { $0["accesskit_id"] as? String }
        try require(ids.count == nodes.count && Set(ids).count == ids.count, "Duplicate or missing AccessKit IDs")
    }
}

func smallPDF() -> Data {
    var pdf = "%PDF-1.4\n"
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>",
    ]
    var offsets: [Int] = []
    for (index, object) in objects.enumerated() {
        offsets.append(pdf.utf8.count)
        pdf += "\(index + 1) 0 obj\n\(object)\nendobj\n"
    }
    let table = pdf.utf8.count
    pdf += "xref\n0 4\n0000000000 65535 f \n"
    for offset in offsets { pdf += String(format: "%010d 00000 n \n", offset) }
    pdf += "trailer\n<< /Size 4 /Root 1 0 R >>\nstartxref\n\(table)\n%%EOF\n"
    return Data(pdf.utf8)
}

func smoke(_ window: AXUIElement, profile: URL) throws {
    for (name, role) in [
        ("ax-press", "AXButton"),
        ("ax-disabled", "AXButton"),
        ("Fixture tab", "AXRadioButton"),
        ("ax-input", "AXTextField"),
        ("Fixture table", "AXTable"),
    ] {
        let element = try named(name, in: window)
        let actual = attribute(element, "AXRole") as? String ?? "-"
        let value = attribute(element, "AXValue")
        let enabled = attribute(element, "AXEnabled")
        print("\(name): role=\(actual) enabled=\(enabled.map(String.init(describing:)) ?? "-") value=\(value.map(String.init(describing:)) ?? "-") actions=\(actions(element))")
        try require(actual == role, "Unexpected AXRole for \(name)")
        if name == "ax-disabled" {
            try require((enabled as? NSNumber)?.boolValue == false, "AXEnabled did not report disabled")
        }
    }
    let table = try named("Fixture table", role: "AXTable", in: window)
    let roles = nodes(table).compactMap { attribute($0, "AXRole") as? String }
    let rows = roles.filter { $0 == "AXRow" }.count
    let cells = roles.filter { $0 == "AXCell" }.count
    print("AXTable descendants: rows=\(rows) cells=\(cells)")
    try require(rows == 2 && cells == 4, "Expected a 2×2 native table")
    let heading = try wait("AXHeading") {
        nodes(window).first { attribute($0, "AXRole") as? String == "AXHeading" }
    }
    print("heading: value=\(attribute(heading, "AXValue").map(String.init(describing:)) ?? "-") names=\(names(heading))")
    try press(named("ax-press", in: window))
    _ = try named("Fixture action received", in: window)
    let tree = try wait("AccessKit fixture tree") { Tree(profile) }
    try tree.checkIDs()
    try require(tree.matching("Row").count == 2 && tree.matching("Cell").count == 4, "Expected a 2×2 AccessKit table")
    try require(tree.matching("Heading").count == 1, "Expected one heading")
    print("AXPress changed fixture state; AccessKit tree has two rows and four cells")
}

func workspace(_ window: AXUIElement, profile: URL, names documentNames: [String]) throws {
    let first = try named(documentNames[0], role: "AXRadioButton", in: window)
    let second = try named(documentNames[1], role: "AXRadioButton", in: window)
    let firstRole = attribute(first, "AXRole") as? String
    let secondRole = attribute(second, "AXRole") as? String
    print("document tabs: roles=\(firstRole ?? "-"),\(secondRole ?? "-")")
    try require(firstRole == "AXRadioButton" && secondRole == "AXRadioButton", "Expected document tabs")
    try press(first)
    _ = try wait("tab selection after AXPress") {
        (attribute(first, "AXValue") as? NSNumber)?.boolValue == true ? true : nil
    }
    try press(named("Close \(documentNames[0])", in: window))
    _ = try wait("tab close after AXPress") {
        nodes(window).contains { names($0).contains(documentNames[0]) && attribute($0, "AXRole") as? String == "AXRadioButton" } ? nil : true
    }
    let folder = try named("Documents", role: "AXRow", in: window)
    let before = try wait("expanded Explorer root") {
        Tree(profile)?.matching("TreeItem", "Documents").first
    }
    let expanded = (attribute(folder, "AXExpanded") as? NSNumber)?.boolValue
    let disclosing = (attribute(folder, "AXDisclosing") as? NSNumber)?.boolValue
    let level = (attribute(folder, "AXDisclosureLevel") as? NSNumber)?.intValue
    print("Explorer AXRow: expanded=\(expanded.map(String.init(describing:)) ?? "-") disclosing=\(disclosing.map(String.init(describing:)) ?? "-") level=\(level.map(String.init(describing:)) ?? "-")")
    try require(expanded == true && disclosing == true && level == 0, "Missing native outline state")
    try press(folder)
    let collapsed = try wait("collapsed Explorer root") {
        guard let row = Tree(profile)?.matching("TreeItem", "Documents").first,
              let aria = row["aria"] as? [String: Any], aria["expanded"] as? Bool == false
        else { return nil as [String: Any]? }
        return row
    }
    try require(collapsed["accesskit_id"] as? String == before["accesskit_id"] as? String, "Explorer row changed identity on collapse")
    try require((attribute(folder, "AXDisclosing") as? NSNumber)?.boolValue == false, "AXDisclosing did not change")
    let open = AXUIElementSetAttributeValue(folder, "AXDisclosing" as CFString, kCFBooleanTrue)
    try require(open == .success, "Setting AXDisclosing returned \(open.rawValue)")
    _ = try wait("reopened Explorer root") {
        let aria = Tree(profile)?.matching("TreeItem", "Documents").first?["aria"] as? [String: Any]
        return aria?["expanded"] as? Bool == true ? true : nil
    }
    print("AXPress collapsed the Explorer row and AXDisclosing reopened it with a stable AccessKit ID")
    let tree = try wait("AccessKit workspace tree") { Tree(profile) }
    try tree.checkIDs()
    try require(tree.matching("TabList", "Open documents").count == 1, "Missing document tab list")
    try require(!tree.matching("Toolbar", "Ribbon").isEmpty, "Missing ribbon toolbar")
    print("AXPress switched and closed a document tab; AccessKit tree has unique IDs and a ribbon toolbar")
}

func picker(_ window: AXUIElement, profile: URL) throws {
    let field = try named("Command Palette", role: "AXTextField", in: window)
    let modal = try wait("picker modal") {
        Tree(profile)?.matching("Dialog", "Command Palette").first
    }
    try require(modal["accesskit_id"] != nil, "Picker dialog has no AccessKit ID")
    try require(!nodes(window).contains { names($0).contains("Open documents") }, "Window tabs are exposed behind the modal picker")
    let set = AXUIElementSetAttributeValue(field, "AXValue" as CFString, "Settings" as CFString)
    try require(set == .success, "Setting the picker AXValue returned \(set.rawValue)")
    _ = try wait("selected Settings result") {
        let result = Tree(profile)?.matching("ListBoxOption", "Settings").first?["aria"] as? [String: Any]
        return result?["selected"] as? Bool == true ? true : nil
    }
    try press(named("Settings", role: "AXStaticText", in: window))
    let theme = try named("Theme · Automatic", role: "AXButton", in: window)
    try press(theme)
    let automatic: AXUIElement
    do {
        automatic = try named("Automatic", role: "AXMenuItem", in: window)
    } catch {
        let aria = Tree(profile)?.matching("MenuItem").compactMap { $0["aria"] } ?? []
        print("AccessKit menu after trigger AXPress: \(aria)")
        for node in nodes(window) {
            let role = attribute(node, "AXRole") as? String ?? "-"
            if role.hasPrefix("AXMenu") || names(node).contains("Automatic") {
                print("  \(role) \(names(node))")
            }
        }
        throw error
    }
    let checked = (attribute(automatic, "AXValue") as? NSNumber)?.boolValue
    print("Settings menu Automatic item: AXValue=\(checked.map(String.init(describing:)) ?? "-") actions=\(actions(automatic))")
    try require(checked == true, "Settings menu did not expose checked state")
    try press(named("Dark", role: "AXMenuItem", in: window))
    _ = try named("Theme · Dark", role: "AXButton", in: window)
    print("AXValue searched the modal picker; AXPress opened Settings and changed the theme")
}

func parameter(_ element: AXUIElement, _ name: String, _ argument: CFTypeRef) throws -> CFTypeRef {
    var result: CFTypeRef?
    let status = AXUIElementCopyParameterizedAttributeValue(element, name as CFString, argument, &result)
    guard status == .success, let result else {
        throw ProbeError("\(name) returned \(status.rawValue)")
    }
    return result
}

func axValue(_ range: CFRange) -> AXValue {
    var range = range
    return AXValueCreate(.cfRange, &range)!
}

func rangeValue(_ value: CFTypeRef?) throws -> CFRange {
    guard let value, CFGetTypeID(value) == AXValueGetTypeID() else {
        throw ProbeError("Missing range")
    }
    var range = CFRange()
    try require(AXValueGetValue(value as! AXValue, .cfRange, &range), "Expected an AX range")
    return range
}

func setAttribute(_ element: AXUIElement, _ name: String, _ value: CFTypeRef) throws {
    let status = AXUIElementSetAttributeValue(element, name as CFString, value)
    try require(status == .success, "Setting \(name) returned \(status.rawValue)")
}

final class TextNotifications {
    private var observer: AXObserver?
    private var received: Set<String> = []

    init(_ surface: AXUIElement) throws {
        var pid: pid_t = 0
        try require(AXUIElementGetPid(surface, &pid) == .success, "Could not resolve editor PID")
        let status = AXObserverCreate(pid, { _, _, notification, data in
            if let data {
                Unmanaged<TextNotifications>.fromOpaque(data).takeUnretainedValue()
                    .received.insert(notification as String)
            }
        }, &observer)
        guard status == .success, let observer else {
            throw ProbeError("Could not observe editor notifications: \(status.rawValue)")
        }
        let context = Unmanaged.passUnretained(self).toOpaque()
        for name in [kAXSelectedTextChangedNotification, kAXValueChangedNotification] {
            let status = AXObserverAddNotification(observer, surface, name as CFString, context)
            try require(status == .success, "Observing \(name) returned \(status.rawValue)")
        }
        CFRunLoopAddSource(CFRunLoopGetCurrent(), AXObserverGetRunLoopSource(observer), CFRunLoopMode.defaultMode)
    }

    deinit {
        if let observer {
            CFRunLoopRemoveSource(CFRunLoopGetCurrent(), AXObserverGetRunLoopSource(observer), CFRunLoopMode.defaultMode)
        }
    }

    func waitFor(_ notification: String) throws {
        for _ in 0..<20 {
            if received.remove(notification) != nil { return }
            CFRunLoopRunInMode(CFRunLoopMode.defaultMode, 0.1, true)
        }
        throw ProbeError("No \(notification) notification")
    }
}

let editorSource = "# Agreement\r\n\nPay **now** to {{deal.buyer}}. 🎉 e\u{301} שלום. \\* literal. "
    + String(repeating: "A reasonably long sentence. ", count: 15) + "\n"
    + String(repeating: "A line offscreen.\n", count: 100) + "Final target.\r"

func archiveCommand(_ name: String, _ arguments: [String], in directory: URL) throws -> Data {
    let process = Process()
    process.executableURL = URL(fileURLWithPath: "/usr/bin/\(name)")
    process.arguments = arguments
    process.currentDirectoryURL = directory
    let output = Pipe()
    process.standardOutput = output
    try process.run()
    let bytes = output.fileHandleForReading.readDataToEndOfFile()
    process.waitUntilExit()
    try require(process.terminationStatus == 0, "\(name) returned \(process.terminationStatus)")
    return bytes
}

func makeEditorFolio(_ path: URL, source: String, profile: URL, annex: String? = nil) throws {
    let directory = profile.appendingPathComponent(UUID().uuidString, isDirectory: true)
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: false)
    let name = path.deletingPathExtension().lastPathComponent
    func member(_ name: String, _ file: String) -> [String: String] {
        ["id": UUID().uuidString.replacingOccurrences(of: "-", with: "").lowercased(),
         "file": file, "name": name]
    }
    var documents = [member(name, "text.fdoc")]
    var files = ["info.json", "text.fdoc", "settings.json", "fields/deal.json"]
    if let annex {
        documents.append(member("Annex", "annex.fdoc"))
        files.append("annex.fdoc")
        try Data(annex.utf8).write(to: directory.appendingPathComponent("annex.fdoc"))
    }
    let info = ["com.synckhub.folio": ["version": 1, "parts": documents]]
    try JSONSerialization.data(withJSONObject: info).write(to: directory.appendingPathComponent("info.json"))
    try Data("{}".utf8).write(to: directory.appendingPathComponent("settings.json"))
    let fields = directory.appendingPathComponent("fields")
    try FileManager.default.createDirectory(at: fields, withIntermediateDirectories: true)
    try Data("{\"buyer\":\"Harbor Analytics\"}".utf8).write(to: fields.appendingPathComponent("deal.json"))
    try Data(source.utf8).write(to: directory.appendingPathComponent("text.fdoc"))
    _ = try archiveCommand("zip", ["-q", "-0", path.path] + files, in: directory)
}

func folioEditor(_ window: AXUIElement, profile: URL) throws {
    let path = profile.appendingPathComponent("Documents/Beta.folio")
    let normalized = editorSource.replacingOccurrences(of: "\r\n", with: "\n").replacingOccurrences(of: "\r", with: "\n")
    for mode in ["Plain Text", "Rich Text"] {
        try press(named(mode, role: "AXButton", in: window))
        let surface = try named("\(mode) editor", role: "AXTextArea", in: window)
        let notifications = try TextNotifications(surface)
        let expected = mode == "Plain Text" ? normalized : normalized
            .replacingOccurrences(of: "# Agreement", with: "Agreement")
            .replacingOccurrences(of: "**now**", with: "now")
            .replacingOccurrences(of: "{{deal.buyer}}", with: "Harbor Analytics")
            .replacingOccurrences(of: "\\*", with: "*")
        let total = (expected as NSString).length
        try require((attribute(surface, "AXNumberOfCharacters") as? NSNumber)?.intValue == total, "Unexpected UTF-16 text length in \(mode)")
        let full = try parameter(surface, "AXStringForRange", axValue(CFRange(location: 0, length: total))) as? String
        try require(full == expected, "Unexpected AXStringForRange in \(mode): \(String(describing: full?.prefix(100)))")
        let blank = try rangeValue(parameter(surface, "AXRangeForLine", 1 as NSNumber))
        try require(blank.length == 1, "Blank line must retain its newline")
        let emoji = (expected as NSString).range(of: "🎉")
        let emojiRange = try rangeValue(parameter(surface, "AXRangeForIndex", emoji.location as NSNumber))
        try require(emojiRange.location == emoji.location && emojiRange.length == 2, "Wrong emoji range")
        let accent = (expected as NSString).range(of: "e\u{301}")
        let accentRange = try rangeValue(parameter(surface, "AXRangeForIndex", accent.location as NSNumber))
        try require(accentRange.location == accent.location && accentRange.length == 2, "Wrong combining character range")
        if mode == "Rich Text" {
            let field = (expected as NSString).range(of: "Harbor Analytics")
            try setAttribute(surface, "AXSelectedTextRange", axValue(CFRange(location: field.location + 2, length: 0)))
            _ = try wait("caret at atomic field edge") {
                guard let caret = try? rangeValue(attribute(surface, "AXSelectedTextRange")) else { return nil as Bool? }
                return caret.location == field.location && caret.length == 0 ? true : nil
            }
        }

        let target = (expected as NSString).range(of: "Final target.")
        try setAttribute(surface, "AXSelectedTextRange", axValue(CFRange(location: target.location, length: target.length)))
        _ = try wait("offscreen target selection") {
            (attribute(surface, "AXSelectedText") as? String) == "Final target." ? true : nil
        }
        try notifications.waitFor(kAXSelectedTextChangedNotification)
        let line = (attribute(surface, "AXInsertionPointLineNumber") as? NSNumber)?.intValue ?? 0
        try require(line >= 100, "Insertion point did not reach the offscreen line")
        let frame = try wait("visible bounds after selecting offscreen text") {
            guard let result = try? parameter(surface, "AXBoundsForRange", axValue(CFRange(location: target.location, length: target.length))),
                  CFGetTypeID(result) == AXValueGetTypeID() else { return nil as CGRect? }
            var rect = CGRect.zero
            return AXValueGetValue(result as! AXValue, .cgRect, &rect) && rect.width > 0 ? rect : nil
        }
        var point = CGPoint(x: frame.minX + 1, y: frame.midY)
        let hit = try rangeValue(parameter(surface, "AXRangeForPosition", AXValueCreate(.cgPoint, &point)!))
        try require(hit.location == target.location, "Range hit testing returned \(hit.location), expected \(target.location)")

        let word = (expected as NSString).range(of: "now")
        try setAttribute(surface, "AXSelectedTextRange", axValue(CFRange(location: word.location, length: word.length)))
        _ = try wait("selected word") { (attribute(surface, "AXSelectedText") as? String) == "now" ? true : nil }
        try setAttribute(surface, "AXSelectedText", "soon" as CFString)
        let changed = expected.replacingOccurrences(of: "now", with: "soon")
        _ = try wait("selected-text replacement") { (attribute(surface, "AXValue") as? String) == changed ? true : nil }
        try notifications.waitFor(kAXValueChangedNotification)
        let caret = try rangeValue(attribute(surface, "AXSelectedTextRange"))
        try require(caret.location == word.location + 4 && caret.length == 0, "Replacement did not collapse selection")
        try press(named("Save", role: "AXButton", in: window))
        _ = try wait("byte-exact accessible edit on disk") {
            (try? archiveCommand("unzip", ["-p", path.path, "text.fdoc"], in: profile))
                == Data(editorSource.replacingOccurrences(of: "now", with: "soon").utf8) ? true : nil
        }

        // A background Accessory window can invoke the same Undo command
        // through its ribbon. Exercise the system menu in the foreground pass.
        try press(named("Undo", role: "AXButton", in: window))
        _ = try wait("Undo restores text") { (attribute(surface, "AXValue") as? String) == expected ? true : nil }
        let restored = try rangeValue(attribute(surface, "AXSelectedTextRange"))
        try require(restored.location == word.location && restored.length == word.length, "Undo did not restore the selection")
        try press(named("Redo", role: "AXButton", in: window))
        _ = try wait("Redo restores changed text") { (attribute(surface, "AXValue") as? String) == changed ? true : nil }
        try press(named("Undo", role: "AXButton", in: window))
        _ = try wait("fixture reset") { (attribute(surface, "AXValue") as? String) == expected ? true : nil }
        print("\(mode): \(total) UTF-16 units, blank line, emoji and combining ranges, offscreen caret line \(line), range bounds/hit, selection/value notifications, replacement bytes and Undo/Redo verified via the ribbon")

        try press(named("Alpha", role: "AXRadioButton", in: window))
        let other = try wait("other member") {
            nodes(window).first { (attribute($0, "AXRole") as? String) == "AXTextArea"
                && (attribute($0, "AXValue") as? String)?.contains("Alpha member") == true }
        }
        let stale = AXUIElementSetAttributeValue(surface, "AXSelectedText" as CFString, "stale" as CFString)
        let otherValue = attribute(other, "AXValue") as? String
        try require(otherValue?.contains("Alpha member") == true && otherValue?.contains("stale") == false, "Stale element edited another member")
        print("\(mode): old editor setter returned \(stale.rawValue) after tab switch")
        try press(named("Beta", role: "AXRadioButton", in: window))
        _ = try wait("return to edited document") {
            nodes(window).first { (attribute($0, "AXRole") as? String) == "AXTextArea"
                && (attribute($0, "AXValue") as? String)?.contains("Agreement") == true }
        }
    }
    let tree = try wait("Folio editor tree") {
        guard let tree = Tree(profile), tree.matching("MultilineTextInput", "Rich Text editor").count == 1 else {
            return nil as Tree?
        }
        return tree
    }
    try tree.checkIDs()
    let rich = try named("Rich Text editor", role: "AXTextArea", in: window)
    try press(named("Plain Text", role: "AXButton", in: window))
    let plain = try named("Plain Text editor", role: "AXTextArea", in: window)
    let stale = AXUIElementSetAttributeValue(rich, "AXSelectedText" as CFString, "stale" as CFString)
    try require((attribute(plain, "AXValue") as? String) == normalized, "Old Rich Text element edited Plain Text")
    print("Old Rich Text setter after mode change: \(stale.rawValue)")
}

enum Scene: String, CaseIterable {
    case smoke, workspace, picker, editor, structure
}

let structureHeading = "Règles 🎉 e\u{301} " + String(repeating: "A substantially longer heading. ", count: 15)
let structureSource = "### \(structureHeading){#schedule}\n\n"
    + "|= Party 🎉 | Início |\n| 東京 | Amount |\n| Payment |= Due e\u{301} |\n\n"
    + "#. Pay {start=5}\n7. Deliver\n\n"
    + "See [café](https://example.test/) and [schedule](#schedule) for {{deal.buyer}} and {{=1+2}}.\n\n"
    + "![Firma](assets/signature.png)\n\n```rust\nlet due = 3;\n```\n"
let previewSource = "First page.\n[page break]\nSecond page 🎉.\n"

func documentStructure(_ window: AXUIElement, profile: URL) throws {
    for mode in ["Plain Text", "Rich Text"] {
        try press(named(mode, role: "AXButton", in: window))
        let surface = try named("\(mode) editor", role: "AXTextArea", in: window)
        let heading = try named(structureHeading.trimmingCharacters(in: .whitespaces), role: "AXHeading", in: surface)
        try require((attribute(heading, "AXValue") as? NSNumber)?.intValue == 3, "Heading level")
        try press(heading)
        let value = attribute(surface, "AXValue") as? String ?? ""
        let headingStart = (value as NSString).range(of: "Règles 🎉")
        let headingEnd = (value as NSString).range(of: "longer heading.", options: .backwards)
        try require(headingStart.location != NSNotFound && headingEnd.location != NSNotFound, "Heading text range")
        let firstLine = try parameter(surface, "AXLineForIndex", headingStart.location as NSNumber) as? NSNumber
        let lastLine = try parameter(surface, "AXLineForIndex", headingEnd.location as NSNumber) as? NSNumber
        try require((firstLine?.intValue ?? -1) < (lastLine?.intValue ?? -1), "Heading should wrap across native visual lines")
        let table = try wait("editor AXTable") {
            nodes(surface).first { (attribute($0, "AXRole") as? String) == "AXTable" }
        }
        let rows = elements(table, "AXRows")
        try require(rows.count == 3, "Table AXRows")
        try require((attribute(table, "AXColumnCount") as? NSNumber)?.intValue == 2, "Table AXColumnCount")
        let cell = try named("Amount", role: "AXCell", in: rows[1])
        let col = try rangeValue(attribute(cell, "AXColumnIndexRange"))
        let row = try rangeValue(attribute(cell, "AXRowIndexRange"))
        try require(row.location == 1 && row.length == 1 && col.location == 1 && col.length == 1, "Cell coordinates")
        let headers = elements(cell, "AXColumnHeaderUIElements")
        try require(headers.count == 1 && names(headers[0]).contains("Due e\u{301}"), "Later-row column header")
        let party = try named("東京", role: "AXCell", in: rows[1])
        try require(elements(party, "AXColumnHeaderUIElements").first.map(names)?.contains("Party 🎉") == true, "Mixed-row column header")

        let first = (value as NSString).range(of: "Party 🎉")
        let last = (value as NSString).range(of: "Due e\u{301}")
        try require(first.location != NSNotFound && last.location != NSNotFound, "Table missing in editor value")
        let span = CFRange(location: first.location, length: last.location + last.length - first.location)
        let tableText = try parameter(surface, "AXStringForRange", axValue(span)) as? String
        let expected = mode == "Rich Text"
            ? "Party 🎉 Início\n東京 Amount\nPayment Due e\u{301}"
            : "Party 🎉 | Início |\n| 東京 | Amount |\n| Payment |= Due e\u{301}"
        try require(tableText == expected, "Table range in \(mode): \(String(describing: tableText))")
        let link = try named("café", role: "AXLink", in: surface)
        try require((attribute(link, "AXURL") as? URL)?.absoluteString == "https://example.test/", "Link AXURL")
        let reference = try named("schedule", role: "AXLink", in: surface)
        try require((attribute(reference, "AXHelp") as? String) == "Reference target #schedule", "Reference target")
        for label in ["Label schedule", "Start value 5", "Formula 1+2", "Picture description Firma",
                      "Code language rust", "Automatic clause number", "Typed clause number 7."] {
            _ = try named(label, role: "AXButton", in: surface)
        }
        let field = try named("Field deal.buyer", role: "AXButton", in: surface)
        try press(field)
        if mode == "Rich Text" {
            try press(named("Plain Text", role: "AXButton", in: window))
        }
        let plain = try named("Plain Text editor", role: "AXTextArea", in: window)
        let expectedCaret = (structureSource as NSString).range(of: "buyer}}").location
        _ = try wait("source caret at field name") {
            guard let caret = try? rangeValue(attribute(plain, "AXSelectedTextRange")) else { return nil as Bool? }
            return caret.location == expectedCaret && caret.length == 0 ? true : nil
        }
        print("\(mode): wrapped heading level 3, 3×2 mixed-header table, cell coordinates and later-row header, Unicode table range, links, seven metadata labels and field source caret \(expectedCaret)")
    }
    if let tree = Tree(profile) { try tree.checkIDs() }

    try press(named("Alpha", role: "AXRadioButton", in: window))
    _ = try wait("preview fixture document") {
        nodes(window).first {
            attribute($0, "AXRole") as? String == "AXTextArea"
                && (attribute($0, "AXValue") as? String)?.hasPrefix("First page.") == true
        }
    }
    try press(named("Print Preview", role: "AXButton", in: window))
    let picker: AXUIElement
    do {
        picker = try named("print-preview-page-picker", role: "AXIncrementor", in: window)
    } catch {
        print("Preview control tree: \(Tree(profile)?.matching("SpinButton").compactMap { $0["aria"] } ?? [])")
        for node in nodes(window) where names(node).contains(where: { $0.localizedCaseInsensitiveContains("preview") || $0.hasPrefix("Page ") }) {
            print("  \(attribute(node, "AXRole") as? String ?? "-") \(names(node))")
        }
        throw error
    }
    func expectPage(_ index: Int) throws {
        _ = try wait("preview page \(index)") {
            (attribute(picker, "AXValue") as? NSNumber)?.intValue == index ? true : nil
        }
    }
    try expectPage(1)
    func adjust(_ action: String) throws {
        let status = AXUIElementPerformAction(picker, action as CFString)
        try require(status == .success, "\(action) returned \(status.rawValue)")
    }
    try adjust("AXIncrement")
    try expectPage(2)
    try adjust("AXDecrement")
    try expectPage(1)
    try setAttribute(picker, "AXValue", 3 as NSNumber)
    try expectPage(3)
    try press(named("Page 3", role: "AXButton", in: window))
    let rich = try named("Rich Text editor", role: "AXTextArea", in: window)
    let value = attribute(rich, "AXValue") as? String ?? ""
    let third = (value as NSString).range(of: "Third page")
    let selected = try rangeValue(attribute(rich, "AXSelectedTextRange"))
    try require(third.location != NSNotFound && selected.location == third.location && selected.length == 0,
                "Preview page jump did not set its source caret")
    let annex = try named("Annex", role: "AXRadioButton", in: window)
    try require((attribute(annex, "AXValue") as? NSNumber)?.boolValue == true, "Preview jump did not select the annex")
    print("Print Preview: AXIncrement 1→2, AXDecrement 2→1, AXValue jump to 3, page AXPress selected the annex and its source caret")
}

func run(_ executable: URL, scene: Scene) throws {
    let profile = FileManager.default.temporaryDirectory
        .appendingPathComponent("shell-ax-\(UUID().uuidString)", isDirectory: true)
    try FileManager.default.createDirectory(at: profile, withIntermediateDirectories: false)
    defer { try? FileManager.default.removeItem(at: profile) }
    let process = Process()
    process.executableURL = executable
    process.currentDirectoryURL = profile
    var environment = ProcessInfo.processInfo.environment.filter {
        !$0.key.hasPrefix("FOLIO_") && !$0.key.hasPrefix("PDF_") && !$0.key.hasPrefix("SHELL_AX_")
    }
    environment["SHELL_AX_PROFILE"] = profile.path
    var documentNames: [String] = []
    if scene == .smoke {
        environment["SHELL_AX_SMOKE"] = "1"
    } else {
        if scene == .picker { environment["SHELL_AX_PICKER"] = "1" }
        let folio = executable.lastPathComponent == "folio"
        let documentFixture = scene == .editor || scene == .structure
        let suffix = documentFixture ? "folio" : folio ? "md" : "pdf"
        let files = ["Alpha", "Beta"].map { "\($0).\(suffix)" }
        let documents = profile.appendingPathComponent("Documents", isDirectory: true)
        try FileManager.default.createDirectory(at: documents, withIntermediateDirectories: false)
        process.arguments = [documents.path] + (try files.map { file in
            let path = documents.appendingPathComponent(file)
            if documentFixture {
                let source = scene == .structure
                    ? (file.hasPrefix("Alpha") ? previewSource : structureSource)
                    : (file.hasPrefix("Alpha") ? "# Alpha member\n" : editorSource)
                try makeEditorFolio(
                    path, source: source, profile: profile,
                    annex: scene == .structure && file.hasPrefix("Alpha") ? "Third page 東京.\n" : nil
                )
            } else {
                try (folio ? Data("# Fixture\n".utf8) : smallPDF()).write(to: path)
            }
            return path.path
        })
        documentNames = files
    }
    process.environment = environment
    print("\n\(executable.lastPathComponent) \(scene.rawValue): executable=\(executable.path)")
    try process.run()
    defer {
        if process.isRunning { process.terminate() }
        process.waitUntilExit()
    }
    var buffer = [CChar](repeating: 0, count: 4 * Int(MAXPATHLEN))
    let length = proc_pidpath(process.processIdentifier, &buffer, UInt32(buffer.count))
    let actual = URL(fileURLWithPath: String(decoding: buffer.prefix { $0 != 0 }.map { UInt8(bitPattern: $0) }, as: UTF8.self))
        .resolvingSymlinksInPath()
    try require(length > 0 && actual.path == executable.path, "Unexpected executable for the child PID")
    let application = AXUIElementCreateApplication(process.processIdentifier)
    AXUIElementSetMessagingTimeout(application, 0.6)
    let window = try wait("AXWindows for \(executable.lastPathComponent)") {
        elements(application, "AXWindows").first
    }
    switch scene {
    case .smoke:
        try smoke(window, profile: profile)
    case .workspace:
        try workspace(window, profile: profile, names: documentNames)
    case .picker:
        try picker(window, profile: profile)
    case .editor:
        try folioEditor(window, profile: profile)
    case .structure:
        try documentStructure(window, profile: profile)
    }
}

setvbuf(stdout, nil, _IOLBF, 0)

do {
    print("AXIsProcessTrusted=\(AXIsProcessTrusted())")
    try require(AXIsProcessTrusted(), "AX client permission is unavailable")
    let root = URL(fileURLWithPath: FileManager.default.currentDirectoryPath).resolvingSymlinksInPath()
    try require(FileManager.default.fileExists(atPath: root.appendingPathComponent("apps/folio/app.json").path), "Run from the Folio worktree")
    let build = root.appendingPathComponent("target/debug")
    let binaries = ["folio"]
    let arguments = Array(CommandLine.arguments.dropFirst())
    let editorOnly = arguments.contains("--editor")
    let structureOnly = arguments.contains("--structure")
    let requested = arguments.filter { $0 != "--editor" && $0 != "--structure" }
    try require(requested.allSatisfy { binaries.contains($0) }, "Expected folio")
    var failures = 0
    for name in requested.isEmpty ? binaries : requested {
        let executable = build.appendingPathComponent(name).resolvingSymlinksInPath()
        try require(executable.deletingLastPathComponent().path == build.path &&
            FileManager.default.isExecutableFile(atPath: executable.path), "Expected worktree binary at \(executable.path)")
        let scenes: [Scene] = structureOnly ? [.structure] : editorOnly ? [.editor] : Scene.allCases
        for scene in scenes where (scene != .editor && scene != .structure) || name == "folio" {
            do {
                try run(executable, scene: scene)
            } catch {
                failures += 1
                print("FAIL: \(error)")
            }
        }
    }
    exit(failures == 0 ? 0 : 1)
} catch {
    print("FAIL: \(error)")
    exit(1)
}
