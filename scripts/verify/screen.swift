import AppKit
import ApplicationServices
import Vision

let deepest = 60
let pause = 0.3
var limit = 30.0
var program = "meh-app"

func fail(_ why: String) -> Never {
    FileHandle.standardError.write(Data("\(why)\n".utf8))
    exit(1)
}

func read<T>(_ node: AXUIElement, _ name: String) -> T? {
    var value: CFTypeRef?
    guard AXUIElementCopyAttributeValue(node, name as CFString, &value) == .success else { return nil }
    return value as? T
}

func placed(_ node: AXUIElement) -> CGRect? {
    var (position, size): (CFTypeRef?, CFTypeRef?)
    guard AXUIElementCopyAttributeValue(node, kAXPositionAttribute as CFString, &position) == .success,
        AXUIElementCopyAttributeValue(node, kAXSizeAttribute as CFString, &size) == .success
    else { return nil }
    var place = CGRect.zero
    AXValueGetValue(position as! AXValue, .cgPoint, &place.origin)
    AXValueGetValue(size as! AXValue, .cgSize, &place.size)
    return place
}

func names(_ node: AXUIElement) -> [String] {
    [kAXTitleAttribute, kAXDescriptionAttribute, kAXValueAttribute].compactMap { read(node, $0) as String? }.filter { !$0.isEmpty }
}

func role(_ node: AXUIElement) -> String {
    read(node, kAXRoleAttribute) ?? "?"
}

func running() -> [pid_t] {
    var all = [pid_t](repeating: 0, count: 8192)
    let count = Int(proc_listallpids(&all, Int32(all.count * MemoryLayout<pid_t>.stride)))
    return all.prefix(max(count, 0)).filter { its in
        var path = [CChar](repeating: 0, count: 4096)
        guard proc_pidpath(its, &path, UInt32(path.count)) > 0 else { return false }
        return URL(fileURLWithPath: String(cString: path)).lastPathComponent == program
    }
}

func windows() -> [AXUIElement] {
    running().flatMap { its -> [AXUIElement] in
        read(AXUIElementCreateApplication(its), kAXWindowsAttribute) ?? []
    }
}

struct Shown {
    let node: AXUIElement
    let window: AXUIElement
    let depth: Int
    let names: [String]
}

func shown() -> [Shown] {
    var all: [Shown] = []
    func add(_ node: AXUIElement, _ window: AXUIElement, _ depth: Int) {
        all.append(Shown(node: node, window: window, depth: depth, names: names(node)))
        guard depth < deepest else { return }
        for child in read(node, kAXChildrenAttribute) as [AXUIElement]? ?? [] { add(child, window, depth + 1) }
    }
    for window in windows() { add(window, window, 0) }
    return all.filter { !$0.names.isEmpty }
}

func find(_ name: String) -> Shown? {
    let isIt: (String) -> Bool = name.hasSuffix("*") ? { $0.hasPrefix(name.dropLast()) } : { $0 == name }
    return shown().first { $0.names.contains(where: isIt) }
}

func until<T>(_ what: String, _ look: () -> T?) -> T {
    let end = Date().addingTimeInterval(limit)
    while Date() < end {
        if let found = look() { return found }
        Thread.sleep(forTimeInterval: pause)
    }
    let seen = shown().map { "\(role($0.node)) \($0.names.map { $0.prefix(60) })" }.joined(separator: ", ")
    fail("\(what) within \(Int(limit)) seconds. On screen: \(seen)")
}

func written() -> String {
    let file = FileManager.default.temporaryDirectory.appendingPathComponent("screen.png")
    let picture = Process()
    picture.executableURL = URL(fileURLWithPath: "/usr/sbin/screencapture")
    picture.arguments = ["-x", file.path]
    guard (try? picture.run()) != nil else { fail("there's no screencapture") }
    picture.waitUntilExit()
    let reads = VNRecognizeTextRequest()
    reads.usesLanguageCorrection = false
    do { try VNImageRequestHandler(url: file).perform([reads]) } catch { fail("can't read the screen: \(error)") }
    return (reads.results ?? []).compactMap { $0.topCandidates(1).first?.string }.joined(separator: "\n")
}

func letters(_ text: String) -> String {
    let alike: [Character: Character] = ["i": "l", "1": "l", "|": "l", "0": "o"]
    return String(text.lowercased().map { alike[$0] ?? $0 }.filter { $0.isLetter || $0.isNumber })
}

func tell(_ node: AXUIElement, _ name: String) {
    guard let place = placed(node) else { fail("'\(name)' has no place") }
    let dots = NSScreen.main?.backingScaleFactor ?? 1
    print([place.minX, place.minY, place.width, place.height].map { String(Int($0 * dots)) }.joined(separator: " "))
}

guard AXIsProcessTrusted() else { fail("this may not look at other apps. The image has to allow it") }

var around: AXUIElement?

for step in CommandLine.arguments.dropFirst() {
    let parts = step.split(separator: ":", maxSplits: 1).map(String.init)
    let (does, name) = (parts[0], parts.count > 1 ? parts[1] : "")
    let named = { until("'\(name)' never came") { find(name) } }
    switch does {
    case "see":
        for each in shown() { print(String(repeating: "  ", count: each.depth) + role(each.node), each.names) }
    case "in":
        program = name
    case "within":
        limit = Double(name) ?? limit
    case "wait":
        _ = named()
    case "click":
        let its = named()
        guard let place = placed(its.node), let window = placed(its.window), window.contains(CGPoint(x: place.midX, y: place.midY)) else {
            fail("'\(name)' is out of sight, so a click wouldn't reach it")
        }
        let said = AXUIElementPerformAction(its.node, kAXPressAction as CFString)
        guard said == .success else { fail("'\(name)' can't be clicked: \(said.rawValue)") }
    case "where":
        let its = named()
        around = its.window
        tell(its.node, name)
    case "window":
        guard let its = around ?? windows().first else { fail("\(program) has no window") }
        tell(its, "the window")
    case "read":
        var last = ""
        let end = Date().addingTimeInterval(limit)
        repeat { last = written() } while !letters(last).contains(letters(name)) && Date() < end
        guard letters(last).contains(letters(name)) else { fail("the screen doesn't say '\(name)' within \(Int(limit)) seconds. It says: \(last)") }
    case "wallpaper":
        guard let screen = NSScreen.main else { fail("there's no screen") }
        try! NSWorkspace.shared.setDesktopImageURL(URL(fileURLWithPath: name), for: screen)
    case "copied":
        print(until("nothing was copied") { NSPasteboard.general.string(forType: .string) })
    default:
        fail("don't know \(step)")
    }
}
