import UIKit
import WebKit

@MainActor
enum Drive {
    static let folder: URL? = {
        #if DEBUG
            UserDefaults.standard.string(forKey: "MehDrive").map { URL(fileURLWithPath: $0) }
        #else
            nil
        #endif
    }()

    static weak var page: WKWebView?
    static var opened: ((URL) -> Void)?
    private static var started = false
    private static var done = 0

    static func start() {
        guard let folder, !started else { return }
        started = true
        Task {
            while true {
                try? await Task.sleep(for: .milliseconds(100))
                let next = folder.appendingPathComponent(String(format: "%04d.json", done + 1))
                guard let data = try? Data(contentsOf: next),
                    let command = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
                else { continue }
                done += 1
                let answer = await run(command)
                let file = folder.appendingPathComponent(String(format: "%04d.done.json", done))
                let written = (try? JSONSerialization.data(withJSONObject: answer)) ?? Data("{}".utf8)
                try? written.write(to: file, options: .atomic)
            }
        }
    }

    private static func run(_ command: [String: Any]) async -> [String: Any] {
        let action = command["do"] as? String ?? ""
        let within = Duration.seconds(command["within"] as? Double ?? 20)
        let name = command["name"] as? String
        let text = command["text"] as? String
        let start = ContinuousClock.now
        var last = "nothing happened"
        repeat {
            switch action {
            case "tree":
                return ["ok": true, "tree": Tree.all().map(\.described)]
            case "tap":
                let shown = Tree.matching(name: name, text: text, onScreen: true)
                let matches = shown.isEmpty ? Tree.matching(name: name, text: text, onScreen: false) : shown
                if alertAction(named: name ?? text ?? "") { return ["ok": true] }
                if matches.contains(where: { $0.activate() }) { return ["ok": true] }
                last =
                    matches.isEmpty
                    ? "there's nothing on screen called \(name ?? text ?? "")"
                    : "\(matches[0].said) doesn't do anything when tapped"
            case "act":
                let matches = Tree.matching(name: name, text: nil, onScreen: false)
                if matches.contains(where: { $0.act(text ?? "") }) { return ["ok": true] }
                last = "\(name ?? "") has no action called \(text ?? "")"
            case "type":
                if let field = Tree.field(name: name) {
                    field.becomeFirstResponder()
                    if command["clear"] as? Bool == true {
                        while field.hasText { field.deleteBackward() }
                    }
                    field.insertText(text ?? "")
                    return ["ok": true]
                }
                last = "there's no field called \(name ?? "")"
            case "see":
                if let node = Tree.find(name: name, text: text, onScreen: true) {
                    return ["ok": true, "label": node.label, "value": node.value, "traits": node.traits]
                }
                last = "never saw \(name ?? text ?? "")"
            case "gone":
                if Tree.find(name: name, text: text, onScreen: true) == nil { return ["ok": true] }
                last = "\(name ?? text ?? "") is still there"
            case "page_see":
                if await pageHas(text ?? "") { return ["ok": true] }
                last = "the conversation never said \(text ?? "")"
            case "page_tap":
                if await pageTap(text ?? "") { return ["ok": true] }
                last = "the conversation has nothing to tap that says \(text ?? "")"
            case "look":
                let window = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
                    .flatMap(\.windows).first { $0.isKeyWindow }
                let shown = window?.traitCollection.userInterfaceStyle == .light ? "light" : "dark"
                let scale = window?.traitCollection.displayScale ?? 1
                let sides = [window?.bounds.width ?? 0, window?.bounds.height ?? 0].map { Int(($0 * scale).rounded()) }.sorted()
                let pixels = "\(sides[0])x\(sides[1])"
                if text == nil || shown == text { return ["ok": true, "look": shown, "pixels": pixels] }
                last = "the app is \(shown), not \(text ?? "")"
            case "open_link":
                guard let link = text.flatMap(URL.init(string:)), let opened else { return ["ok": false, "error": "no link to open"] }
                opened(link)
                return ["ok": true]
            case "dismiss_keyboard":
                UIApplication.shared.sendAction(#selector(UIResponder.resignFirstResponder), to: nil, from: nil, for: nil)
                return ["ok": true]
            default:
                return ["ok": false, "error": "don't know \(action)"]
            }
            try? await Task.sleep(for: .milliseconds(150))
        } while ContinuousClock.now - start < within
        return ["ok": false, "error": last, "seen": Tree.all().filter(\.onScreen).map(\.described)]
    }

    private static func alertAction(named title: String) -> Bool {
        typealias Handler = @convention(block) (UIAlertAction) -> Void
        let windows = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.flatMap(\.windows)
        for window in windows {
            var shown = window.rootViewController
            while let one = shown {
                if let alert = one as? UIAlertController, let action = alert.actions.first(where: { $0.title == title }) {
                    let handler = action.value(forKey: "handler").map { unsafeBitCast($0 as AnyObject, to: Handler.self) }
                    alert.dismiss(animated: false) { handler?(action) }
                    return true
                }
                shown = one.presentedViewController
            }
        }
        return false
    }

    private static func evaluate(_ js: String) async -> Any? {
        guard let page else { return nil }
        return try? await page.evaluateJavaScript(js)
    }

    private static func quoted(_ text: String) -> String {
        let data = (try? JSONSerialization.data(withJSONObject: [text])) ?? Data("[\"\"]".utf8)
        return String(decoding: data, as: UTF8.self)
    }

    private static func pageHas(_ text: String) async -> Bool {
        await evaluate("document.body.innerText.includes(\(quoted(text))[0])") as? Bool ?? false
    }

    private static func pageTap(_ text: String) async -> Bool {
        let js = """
            (() => {
              const wanted = \(quoted(text))[0];
              const all = [...document.querySelectorAll('button, [role=button], a, summary')];
              const found = all.filter((one) => one.innerText.includes(wanted) && one.offsetParent !== null);
              const smallest = found.sort((a, b) => a.innerText.length - b.innerText.length)[0];
              if (!smallest) return false;
              smallest.click();
              return true;
            })()
            """
        return await evaluate(js) as? Bool ?? false
    }
}

@MainActor
struct Node {
    let object: NSObject
    let name: String
    let label: String
    let value: String
    let frame: CGRect

    var said: String { name.isEmpty ? "\"\(label)\"" : name }

    var traits: [String] {
        let all = object.accessibilityTraits
        let named: [(UIAccessibilityTraits, String)] = [
            (.button, "button"), (.selected, "selected"), (.header, "header"), (.notEnabled, "not_enabled"),
            (.staticText, "text"), (.image, "image"),
        ]
        return named.filter { all.contains($0.0) }.map(\.1)
    }

    var onScreen: Bool {
        guard let screen = UIApplication.shared.connectedScenes.compactMap({ $0 as? UIWindowScene }).first?.screen
        else { return false }
        let shown = frame.intersection(screen.bounds)
        return !shown.isNull && shown.width >= 2 && shown.height >= 2
    }

    var described: [String: Any] {
        ["name": name, "label": label, "value": value, "traits": traits, "frame": [frame.minX, frame.minY, frame.width, frame.height].map { Int($0) }]
    }

    func activate() -> Bool {
        if let control = object as? UIControl {
            control.sendActions(for: .touchUpInside)
            return true
        }
        return object.accessibilityActivate()
    }

    func act(_ called: String) -> Bool {
        guard let action = object.accessibilityCustomActions?.first(where: { $0.name == called }) else { return false }
        if let handler = action.actionHandler { return handler(action) }
        return action.target?.perform(action.selector, with: action) != nil
    }
}

@MainActor
enum Tree {
    static func all() -> [Node] {
        var found: [Node] = []
        let windows = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.flatMap(\.windows)
        for window in windows where !window.isHidden {
            walk(window, into: &found, depth: 0)
        }
        return found
    }

    static func find(name: String?, text: String?, onScreen: Bool) -> Node? {
        matching(name: name, text: text, onScreen: onScreen).first
    }

    static func matching(name: String?, text: String?, onScreen: Bool) -> [Node] {
        all().reversed().filter { node in
            if onScreen, !node.onScreen { return false }
            if let name { return node.name == name }
            if let text { return node.label.contains(text) || node.value.contains(text) }
            return false
        }
    }

    static func field(name: String?) -> (UIResponder & UITextInput)? {
        guard let node = find(name: name, text: nil, onScreen: true) else { return nil }
        if let input = node.object as? UIResponder & UITextInput { return input }
        let middle = CGPoint(x: node.frame.midX, y: node.frame.midY)
        let windows = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.flatMap(\.windows)
        for window in windows {
            let point = window.convert(middle, from: nil)
            var view = window.hitTest(point, with: nil)
            while let one = view {
                if let input = one as? UIResponder & UITextInput { return input }
                view = one.superview
            }
            if let input = inputs(in: window).first(where: { $0.convert($0.bounds, to: nil).contains(middle) }) {
                return input
            }
        }
        return nil
    }

    private static func inputs(in view: UIView) -> [UIView & UITextInput] {
        let own = (view as? UIView & UITextInput).map { [$0] } ?? []
        return own + view.subviews.flatMap { inputs(in: $0) }
    }

    private static func identifier(of object: NSObject) -> String {
        if let known = object as? UIAccessibilityIdentification { return known.accessibilityIdentifier ?? "" }
        let getter = #selector(getter: UIAccessibilityIdentification.accessibilityIdentifier)
        guard object.responds(to: getter) else { return "" }
        return object.perform(getter)?.takeUnretainedValue() as? String ?? ""
    }

    private static func walk(_ object: NSObject, into found: inout [Node], depth: Int) {
        guard depth < 120 else { return }
        if let view = object as? UIView {
            if view.isHidden || view.alpha < 0.01 || view is WKWebView { return }
        }
        if object.accessibilityElementsHidden { return }
        let name = identifier(of: object)
        let label = object.accessibilityLabel ?? ""
        let value = object.accessibilityValue ?? ""
        if !name.isEmpty || !label.isEmpty {
            found.append(Node(object: object, name: name, label: label, value: value, frame: object.accessibilityFrame))
        }
        if let children = object.accessibilityElements {
            for child in children {
                if let child = child as? NSObject { walk(child, into: &found, depth: depth + 1) }
            }
        } else {
            let count = object.accessibilityElementCount()
            if count != NSNotFound, count > 0 {
                for index in 0..<count {
                    if let child = object.accessibilityElement(at: index) as? NSObject {
                        walk(child, into: &found, depth: depth + 1)
                    }
                }
            }
        }
        if let view = object as? UIView {
            for sub in view.subviews { walk(sub, into: &found, depth: depth + 1) }
        }
    }
}
