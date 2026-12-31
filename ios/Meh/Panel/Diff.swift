import SwiftUI

extension String {
    var lines: [Substring] {
        split(omittingEmptySubsequences: false) { $0 == "\n" || $0 == "\r\n" }
    }
}

struct Diff: Equatable, Sendable {
    struct Line: Identifiable, Equatable, Sendable {
        enum Kind { case within, added, removed, context }
        let id: Int
        let kind: Kind
        let number: Int?
        let text: String
    }

    let lines: [Line]
    let digits: Int

    init(_ text: String) {
        var lines: [Line] = []
        var (old, new) = (0, 0)
        var isInHunk = false
        func add(_ kind: Line.Kind, _ number: Int?, _ text: Substring) {
            lines.append(Line(id: lines.count, kind: kind, number: number, text: String(text)))
        }
        for line in text.lines {
            if line.hasPrefix("@@"), let hunk = line.firstMatch(of: /^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@ ?(.*)$/) {
                (old, new) = (Int(hunk.1) ?? 0, Int(hunk.2) ?? 0)
                if isInHunk || !hunk.3.isEmpty { add(.within, nil, hunk.3) }
                isInHunk = true
                continue
            }
            guard isInHunk, let sign = line.first else { continue }
            switch sign {
            case "+":
                add(.added, new, line.dropFirst())
                new += 1
            case "-":
                add(.removed, old, line.dropFirst())
                old += 1
            case " ":
                add(.context, new, line.dropFirst())
                (old, new) = (old + 1, new + 1)
            default: continue
            }
        }
        self.lines = lines
        self.digits = String(lines.compactMap(\.number).max() ?? 0).count
    }
}

struct DiffLines: View {
    let diff: Diff
    @Environment(\.look) private var look

    var body: some View {
        if diff.lines.isEmpty {
            Text("There are no lines to show.")
                .font(.control)
                .foregroundStyle(look.quiet)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(12)
        }
        ForEach(diff.lines) { line in
            switch line.kind {
            case .within:
                Text(line.text.isEmpty ? " " : line.text)
                    .font(.mono(Size.fine))
                    .foregroundStyle(look.faint)
                    .lineLimit(1)
                    .padding(.horizontal, 12)
                    .padding(.vertical, 4)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(look.raise)
            case .added:
                CodeLine(number: line.number, sign: "+", text: line.text, colour: look.text, accent: look.added, digits: diff.digits)
                    .background(look.addedRow)
            case .removed:
                CodeLine(number: line.number, sign: "−", text: line.text, colour: look.text, accent: look.removed, digits: diff.digits)
                    .background(look.removedRow)
            case .context:
                CodeLine(number: line.number, sign: "", text: line.text, colour: look.code, digits: diff.digits)
            }
        }
    }
}

struct CodeLine: View {
    static let size: CGFloat = Size.note
    private static let numbers: CGFloat = 34
    private static let digit: CGFloat = 7

    let number: Int?
    let sign: String?
    let text: String
    let colour: Color
    var accent: Color? = nil
    var digits: Int = 0
    @Environment(\.look) private var look
    @Environment(\.textScale) private var scale

    private var count: Int { max(digits, String(number ?? 0).count) }
    private var column: CGFloat { scale.holds(CGFloat(count) * Self.digit) + 12 }

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 0) {
            Text(number.map(String.init) ?? "")
                .font(.mono(Size.fine))
                .foregroundStyle(accent ?? look.faint)
                .lineLimit(1)
                .padding(.leading, 4)
                .padding(.trailing, 8)
                .frame(width: max(Self.numbers, column), alignment: .trailing)
                .accessibilityHidden(true)
            if let sign {
                Text(sign)
                    .font(.mono(Self.size))
                    .foregroundStyle(accent ?? colour)
                    .frame(width: scale.holds(14), alignment: .leading)
            }
            Text(text.isEmpty ? " " : text)
                .font(.mono(Self.size))
                .lineSpacing(4)
                .foregroundStyle(colour)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
                .textSelection(.enabled)
        }
        .padding(.leading, sign != nil ? 3 : 0)
        .padding(.trailing, 10)
        .padding(.vertical, 2)
        .overlay(alignment: .leading) {
            if let accent { accent.frame(width: 3) }
        }
    }
}

struct Counts: View {
    let added: Int
    let removed: Int
    @Environment(\.look) private var look

    init(of pair: [Int]) { (added, removed) = (pair[0], pair[1]) }

    var body: some View {
        HStack(spacing: 6) {
            Text("+\(String(added))").foregroundStyle(look.added)
            Text("−\(String(removed))").foregroundStyle(look.removed)
        }
        .monospacedDigit()
        .fixedSize()
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(added) added, \(removed) removed")
    }
}
