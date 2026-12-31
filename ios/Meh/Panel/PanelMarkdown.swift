import CoreText
import SwiftUI
import UIKit

enum MarkdownAlignment: String, Decodable, Equatable, Sendable {
    case left
    case center
    case right

    init(from decoder: Decoder) throws {
        let raw = try decoder.singleValueContainer().decode(String.self)
        self = Self(rawValue: raw) ?? .left
    }

    var textAlignment: TextAlignment {
        switch self {
        case .left: .leading
        case .center: .center
        case .right: .trailing
        }
    }

    var frameAlignment: Alignment {
        switch self {
        case .left: .leading
        case .center: .center
        case .right: .trailing
        }
    }
}

struct MarkdownInline: Decodable, Equatable, Sendable {
    let text: String
    let bold: Bool
    let italic: Bool
    let strike: Bool
    let code: Bool
    let link: String?

    init(
        text: String,
        bold: Bool = false,
        italic: Bool = false,
        strike: Bool = false,
        code: Bool = false,
        link: String? = nil
    ) {
        self.text = text
        self.bold = bold
        self.italic = italic
        self.strike = strike
        self.code = code
        self.link = link
    }

    private enum CodingKeys: String, CodingKey {
        case text, bold, italic, strike, code, link
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        text = try c.decodeIfPresent(String.self, forKey: .text) ?? ""
        bold = try c.decodeIfPresent(Bool.self, forKey: .bold) ?? false
        italic = try c.decodeIfPresent(Bool.self, forKey: .italic) ?? false
        strike = try c.decodeIfPresent(Bool.self, forKey: .strike) ?? false
        code = try c.decodeIfPresent(Bool.self, forKey: .code) ?? false
        link = try c.decodeIfPresent(String.self, forKey: .link)
    }
}

struct MarkdownListItem: Decodable, Equatable, Sendable {
    let checked: Bool?
    let blocks: [MarkdownBlock]

    private enum CodingKeys: String, CodingKey {
        case checked, blocks
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        checked = try c.decodeIfPresent(Bool.self, forKey: .checked)
        blocks = try c.decodeIfPresent([MarkdownBlock].self, forKey: .blocks) ?? []
    }
}

indirect enum MarkdownBlock: Decodable, Equatable, Sendable {
    case heading(level: Int, runs: [MarkdownInline])
    case paragraph(runs: [MarkdownInline])
    case list(ordered: Bool, start: Int, items: [MarkdownListItem])
    case code(lang: String?, text: String)
    case quote(blocks: [MarkdownBlock])
    case table(align: [MarkdownAlignment], head: [[MarkdownInline]], rows: [[[MarkdownInline]]])
    case rule
    case unsupported

    private enum CodingKeys: String, CodingKey {
        case kind, level, runs, ordered, start, items, lang, text, blocks, align, head, rows
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        switch try c.decodeIfPresent(String.self, forKey: .kind) {
        case "heading":
            self = .heading(
                level: try c.decodeIfPresent(Int.self, forKey: .level) ?? 1,
                runs: try c.decodeIfPresent([MarkdownInline].self, forKey: .runs) ?? []
            )
        case "paragraph":
            self = .paragraph(runs: try c.decodeIfPresent([MarkdownInline].self, forKey: .runs) ?? [])
        case "list":
            self = .list(
                ordered: try c.decodeIfPresent(Bool.self, forKey: .ordered) ?? false,
                start: try c.decodeIfPresent(Int.self, forKey: .start) ?? 1,
                items: try c.decodeIfPresent([MarkdownListItem].self, forKey: .items) ?? []
            )
        case "code":
            self = .code(
                lang: try c.decodeIfPresent(String.self, forKey: .lang),
                text: try c.decodeIfPresent(String.self, forKey: .text) ?? ""
            )
        case "quote":
            self = .quote(blocks: try c.decodeIfPresent([MarkdownBlock].self, forKey: .blocks) ?? [])
        case "table":
            self = .table(
                align: try c.decodeIfPresent([MarkdownAlignment].self, forKey: .align) ?? [],
                head: try c.decodeIfPresent([[MarkdownInline]].self, forKey: .head) ?? [],
                rows: try c.decodeIfPresent([[[MarkdownInline]]].self, forKey: .rows) ?? []
            )
        case "rule":
            self = .rule
        default:
            self = .unsupported
        }
    }
}

struct PanelMarkdownView: View {
    let text: String
    let blocks: [MarkdownBlock]?
    @Environment(Gateway.self) private var gateway

    private var shown: [MarkdownBlock] {
        if let blocks { return blocks }
        guard !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return [] }
        return [.paragraph(runs: [MarkdownInline(text: text)])]
    }

    var body: some View {
        if !shown.isEmpty {
            MarkdownBlocksView(blocks: shown, listDepth: 0, muted: false)
                .textSelection(.enabled)
                .environment(
                    \.openURL,
                    OpenURLAction { url in
                        gateway.tell(["ask": "open_link", "url": url.absoluteString])
                        return .handled
                    }
                )
        }
    }
}

struct CompactMarkdownPreview: View {
    private static let baseMaxHeight: CGFloat = 96
    private static let fadeHeight: CGFloat = 28

    let blocks: [MarkdownBlock]
    let truncated: Bool
    @State private var contentHeight: CGFloat = 0
    @Environment(\.look) private var look
    @Environment(\.textScale) private var scale

    private var maxHeight: CGFloat { scale.holds(Self.baseMaxHeight) }
    private var overflows: Bool { truncated || contentHeight > maxHeight + 1 }

    var body: some View {
        let visible = blocks.filter { $0 != .unsupported }
        if !visible.isEmpty {
            MarkdownBlocksView(blocks: visible, listDepth: 0, muted: true, compact: true, preview: true)
                .fixedSize(horizontal: false, vertical: true)
                .onGeometryChange(for: CGFloat.self, of: \.size.height) { contentHeight = $0 }
                .frame(maxWidth: .infinity, maxHeight: maxHeight, alignment: .topLeading)
                .overlay(alignment: .bottom) {
                    if overflows {
                        LinearGradient(
                            colors: [look.raise.opacity(0), look.raise],
                            startPoint: .top,
                            endPoint: .bottom
                        )
                        .frame(height: Self.fadeHeight)
                        .allowsHitTesting(false)
                    }
                }
                .clipped()
        }
    }
}

private struct MarkdownBlocksView: View {
    let blocks: [MarkdownBlock]
    let listDepth: Int
    let muted: Bool
    var compact = false
    var preview = false

    private var visible: [MarkdownBlock] {
        blocks.filter { $0 != .unsupported }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            ForEach(Array(visible.enumerated()), id: \.offset) { index, block in
                MarkdownBlockView(block: block, listDepth: listDepth, muted: muted, preview: preview)
                    .padding(.top, index == 0 ? 0 : Self.between(visible[index - 1], block, compact: compact, preview: preview))
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private static func between(_ before: MarkdownBlock, _ next: MarkdownBlock, compact: Bool, preview: Bool) -> CGFloat {
        if preview {
            return switch (before, next) {
            case (_, .heading): 6
            case (.heading, _): 3
            case (.rule, _), (_, .rule): 6
            default: 4
            }
        }
        switch (before, next) {
        case (_, .heading(let level, _)):
            return level <= 2 ? 18 : 14
        case (.heading, _):
            return 6
        case (.rule, _), (_, .rule):
            return 14
        case (.paragraph, .list):
            return compact ? 6 : 8
        default:
            return compact ? 8 : 12
        }
    }
}

private struct MarkdownBlockView: View {
    let block: MarkdownBlock
    let listDepth: Int
    let muted: Bool
    var preview = false
    @Environment(\.look) private var look
    @Environment(\.textScale) private var scale

    var body: some View {
        switch block {
        case .heading(let level, let runs):
            headingView(level: level, runs: runs)
        case .paragraph(let runs):
            MarkdownRunsText(
                runs: runs,
                size: preview ? Size.label : Size.body,
                baseWeight: .regular,
                color: muted ? look.quiet : look.text,
                preview: preview
            )
            .lineSpacing(preview ? 3 : 5)
        case .list(let ordered, let start, let items):
            VStack(alignment: .leading, spacing: preview ? 3 : (listDepth == 0 ? 6 : 4)) {
                ForEach(Array(items.enumerated()), id: \.offset) { index, item in
                    MarkdownListItemView(
                        ordered: ordered,
                        number: start + index,
                        item: item,
                        depth: listDepth,
                        muted: muted,
                        preview: preview
                    )
                }
            }
        case .code(let lang, let text):
            MarkdownCodeBlock(lang: lang, text: text, preview: preview)
        case .quote(let blocks):
            MarkdownBlocksView(blocks: blocks, listDepth: listDepth, muted: true, compact: true, preview: preview)
                .padding(.leading, preview ? 10 : 14)
                .padding(.vertical, preview ? 1 : 2)
                .overlay(alignment: .leading) {
                    Capsule()
                        .fill(look.faint)
                        .frame(width: preview ? 2 : 2.5)
                        .padding(.vertical, 2)
                }
        case .table(let align, let head, let rows):
            MarkdownTableView(align: align, head: head, rows: rows, preview: preview)
        case .rule:
            Rectangle()
                .fill(look.line)
                .frame(height: 1)
                .frame(maxWidth: .infinity)
        case .unsupported:
            EmptyView()
        }
    }

    @ViewBuilder
    private func headingView(level: Int, runs: [MarkdownInline]) -> some View {
        if preview {
            let size: CGFloat = level == 1 ? Size.control : Size.label
            let color = level == 1 ? look.text : look.quiet
            MarkdownRunsText(runs: runs, size: size, baseWeight: .semibold, color: color, preview: true)
                .lineSpacing(2)
                .frame(maxWidth: .infinity, alignment: .leading)
        } else {
            let size: CGFloat = switch level {
            case 1: 19
            case 2: 17
            case 3: 15.5
            case 4: 15
            default: 14
            }
            let color = (muted || level >= 6) ? look.quiet : look.text
            VStack(alignment: .leading, spacing: level == 1 ? 6 : 5) {
                MarkdownRunsText(runs: runs, size: size, baseWeight: .semibold, color: color)
                    .lineSpacing(3)
                    .accessibilityAddTraits(.isHeader)
                if level <= 2 && listDepth == 0 {
                    Rectangle()
                        .fill(look.line)
                        .frame(height: 1)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}

private struct MarkdownListItemView: View {
    let ordered: Bool
    let number: Int
    let item: MarkdownListItem
    let depth: Int
    let muted: Bool
    var preview = false
    @Environment(\.look) private var look
    @Environment(\.textScale) private var scale

    private var itemMuted: Bool { muted || item.checked == true }

    var body: some View {
        HStack(alignment: .top, spacing: preview ? 6 : 8) {
            marker
            MarkdownBlocksView(blocks: item.blocks, listDepth: depth + 1, muted: itemMuted, compact: true, preview: preview)
        }
    }

    @ViewBuilder
    private var marker: some View {
        if let checked = item.checked {
            TaskBox(checked: checked)
                .scaleEffect(preview ? 0.85 : 1)
                .padding(.top, scale.holds(preview ? 2 : 3))
                .accessibilityLabel(checked ? "Completed" : "Not completed")
        } else if ordered {
            Text("\(number).")
                .font(.sans(preview ? Size.note : Size.control).monospacedDigit())
                .foregroundStyle(look.quiet)
                .frame(minWidth: scale.holds(preview ? 14 : 18), alignment: .trailing)
                .padding(.top, scale.holds(1))
        } else {
            Group {
                if depth % 2 == 0 {
                    Circle()
                        .fill(look.quiet)
                        .frame(width: preview ? 4 : 5, height: preview ? 4 : 5)
                } else {
                    Circle()
                        .stroke(look.quiet, lineWidth: 1.2)
                        .frame(width: preview ? 4 : 5, height: preview ? 4 : 5)
                }
            }
            .frame(width: preview ? 10 : 14, height: scale.holds(preview ? 17 : 20), alignment: .center)
            .accessibilityHidden(true)
        }
    }
}

private struct TaskBox: View {
    let checked: Bool
    @Environment(\.look) private var look

    var body: some View {
        ZStack {
            if checked {
                RoundedRectangle(cornerRadius: 4)
                    .fill(look.quiet)
                Path { path in
                    path.move(to: CGPoint(x: 3.5, y: 7.8))
                    path.addLine(to: CGPoint(x: 6.4, y: 10.6))
                    path.addLine(to: CGPoint(x: 11.5, y: 4.6))
                }
                .stroke(look.ink, style: StrokeStyle(lineWidth: 1.6, lineCap: .round, lineJoin: .round))
            } else {
                RoundedRectangle(cornerRadius: 4)
                    .stroke(look.faint, lineWidth: 1.4)
            }
        }
        .frame(width: 15, height: 15)
    }
}

private struct MarkdownCodeBlock: View {
    let lang: String?
    let text: String
    var preview = false
    @Environment(\.look) private var look

    var body: some View {
        if preview {
            Text(text)
                .font(.mono(Size.note))
                .foregroundStyle(look.quiet)
                .lineSpacing(2)
                .padding(.horizontal, 8)
                .padding(.vertical, 6)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(look.raise2, in: RoundedRectangle(cornerRadius: Rounded.small))
        } else {
            VStack(alignment: .leading, spacing: 0) {
                if let lang, !lang.isEmpty {
                    Text(lang)
                        .font(.mono(Size.note))
                        .foregroundStyle(look.quiet)
                        .padding(.horizontal, 12)
                        .padding(.vertical, 6)
                    Rectangle()
                        .fill(look.line)
                        .frame(height: 1)
                }
                ScrollView(.horizontal, showsIndicators: false) {
                    Text(text)
                        .font(.mono(Size.label))
                        .foregroundStyle(look.code)
                        .lineSpacing(4)
                        .fixedSize(horizontal: true, vertical: true)
                        .padding(12)
                        .frame(minWidth: 0, alignment: .leading)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(look.panel, in: RoundedRectangle(cornerRadius: Rounded.control))
        }
    }
}

private struct MarkdownTableView: View {
    private static let minColumnWidth: CGFloat = 56
    private static let maxColumnWidth: CGFloat = 260
    private static let cellHorizontalPadding: CGFloat = 12

    let align: [MarkdownAlignment]
    let head: [[MarkdownInline]]
    let rows: [[[MarkdownInline]]]
    var preview = false
    @State private var containerWidth: CGFloat = 0
    @Environment(\.look) private var look
    @Environment(\.textScale) private var scale

    private var columnWidths: [CGFloat] {
        let headFont = markdownUIFont(size: Size.control * scale.factor, bold: true, italic: false, code: false)
        let cellFont = markdownUIFont(size: Size.control * scale.factor, bold: false, italic: false, code: false)
        let codeFont = markdownUIFont(size: max(Size.control * 0.92, Size.note) * scale.factor, bold: false, italic: false, code: true)

        func measure(_ runs: [MarkdownInline], isHeader: Bool) -> CGFloat {
            runs.reduce(0) { total, run in
                let font = run.code ? codeFont : ((isHeader || run.bold) ? headFont : cellFont)
                return total + (run.text as NSString).size(withAttributes: [.font: font]).width
            }
        }

        return head.indices.map { col in
            var widest = measure(head[col], isHeader: true)
            for row in rows where col < row.count {
                widest = max(widest, measure(row[col], isHeader: false))
            }
            let padded = widest.rounded(.up) + Self.cellHorizontalPadding * 2
            return min(max(padded, Self.minColumnWidth), Self.maxColumnWidth)
        }
    }

    var body: some View {
        if !head.isEmpty {
            if preview {
                VStack(alignment: .leading, spacing: 0) {
                    HStack(alignment: .top, spacing: 8) {
                        ForEach(Array(head.enumerated()), id: \.offset) { col, runs in
                            let colAlign = col < align.count ? align[col] : .left
                            MarkdownRunsText(
                                runs: runs,
                                size: Size.note,
                                baseWeight: .semibold,
                                color: look.quiet,
                                alignment: colAlign,
                                preview: true
                            )
                        }
                    }
                    .padding(.horizontal, 8)
                    .padding(.vertical, 5)
                    Rectangle()
                        .fill(look.line)
                        .frame(height: 1)
                    ForEach(Array(rows.enumerated()), id: \.offset) { rowIndex, row in
                        if rowIndex > 0 {
                            Rectangle()
                                .fill(look.line.opacity(0.6))
                                .frame(height: 1)
                        }
                        HStack(alignment: .top, spacing: 8) {
                            ForEach(Array(row.enumerated()), id: \.offset) { col, runs in
                                let colAlign = col < align.count ? align[col] : .left
                                MarkdownRunsText(
                                    runs: runs,
                                    size: Size.note,
                                    baseWeight: .regular,
                                    color: look.quiet,
                                    alignment: colAlign,
                                    preview: true
                                )
                            }
                        }
                        .padding(.horizontal, 8)
                        .padding(.vertical, 5)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(look.raise2, in: RoundedRectangle(cornerRadius: Rounded.small))
            } else {
                let widths = columnWidths
                let tableWidth = max(widths.reduce(0, +), containerWidth)
                ScrollView(.horizontal, showsIndicators: false) {
                    VStack(alignment: .leading, spacing: 0) {
                        HStack(alignment: .top, spacing: 0) {
                            ForEach(Array(head.enumerated()), id: \.offset) { col, runs in
                                let colAlign = col < align.count ? align[col] : .left
                                MarkdownRunsText(
                                    runs: runs,
                                    size: Size.control,
                                    baseWeight: .semibold,
                                    color: look.quiet,
                                    alignment: colAlign
                                )
                                .padding(.horizontal, Self.cellHorizontalPadding)
                                .padding(.vertical, 8)
                                .frame(width: widths[col], alignment: colAlign.frameAlignment)
                            }
                        }
                        Rectangle()
                            .fill(look.line)
                            .frame(width: tableWidth, height: 1)
                        ForEach(Array(rows.enumerated()), id: \.offset) { rowIndex, row in
                            if rowIndex > 0 {
                                Rectangle()
                                    .fill(look.line.opacity(0.6))
                                    .frame(width: tableWidth, height: 1)
                            }
                            HStack(alignment: .top, spacing: 0) {
                                ForEach(Array(row.enumerated()), id: \.offset) { col, runs in
                                    let colAlign = col < align.count ? align[col] : .left
                                    let width = col < widths.count ? widths[col] : Self.minColumnWidth
                                    MarkdownRunsText(
                                        runs: runs,
                                        size: Size.control,
                                        baseWeight: .regular,
                                        color: look.text,
                                        alignment: colAlign
                                    )
                                    .padding(.horizontal, Self.cellHorizontalPadding)
                                    .padding(.vertical, 8)
                                    .frame(width: width, alignment: colAlign.frameAlignment)
                                }
                            }
                        }
                    }
                    .frame(minWidth: tableWidth, alignment: .leading)
                }
                .onGeometryChange(for: CGFloat.self, of: \.size.width) { containerWidth = $0 }
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(look.panel, in: RoundedRectangle(cornerRadius: Rounded.control))
            }
        }
    }
}

private struct MarkdownRunsText: View {
    let runs: [MarkdownInline]
    let size: CGFloat
    let baseWeight: Font.Weight
    let color: Color
    var alignment: MarkdownAlignment = .left
    var preview = false
    @Environment(\.look) private var look
    @Environment(\.textScale) private var scale

    var body: some View {
        Text(attributed)
            .multilineTextAlignment(alignment.textAlignment)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: alignment.frameAlignment)
            .tint(color)
    }

    private var attributed: AttributedString {
        var result = AttributedString()
        for run in runs {
            var part = AttributedString(run.text)
            let isBold = run.bold || baseWeight == .semibold
            if run.code {
                let codeSize = max(size * 0.92, Size.note) * scale.factor
                part.font = Font(markdownUIFont(size: codeSize, bold: isBold, italic: run.italic, code: true))
                part.foregroundColor = run.link != nil ? color : (color == look.quiet ? look.quiet : look.code)
                part.backgroundColor = preview ? look.raise2 : look.raise
            } else {
                part.font = Font(markdownUIFont(size: size * scale.factor, bold: isBold, italic: run.italic, code: false))
                part.foregroundColor = color
            }
            if run.strike {
                part.strikethroughStyle = .single
            }
            if !preview, let link = run.link, let url = URL(string: link) {
                part.link = url
                part.underlineStyle = Text.LineStyle(pattern: .solid, color: look.underline)
            }
            result.append(part)
        }
        return result
    }
}

private func markdownUIFont(size: CGFloat, bold: Bool, italic: Bool, code: Bool) -> UIFont {
    let postScriptName = switch (code, bold) {
    case (true, true): "GeistMono-SemiBold"
    case (true, false): "GeistMono-Regular"
    case (false, true): "Geist-SemiBold"
    case (false, false): "Geist-Regular"
    }
    let base = UIFont(name: postScriptName, size: size)
        ?? (code ? .monospacedSystemFont(ofSize: size, weight: bold ? .semibold : .regular)
            : .systemFont(ofSize: size, weight: bold ? .semibold : .regular))
    guard italic else { return base }
    var oblique = CGAffineTransform(a: 1, b: 0, c: 0.2, d: 1, tx: 0, ty: 0)
    return CTFontCreateCopyWithAttributes(base as CTFont, size, &oblique, nil) as UIFont
}
