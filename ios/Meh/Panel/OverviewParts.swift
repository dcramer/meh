import SwiftUI

enum OverviewLayout {
    static let width: CGFloat = 640
    static let betweenSections: CGFloat = 12
    static let underHeading: CGFloat = 4
    static let top: CGFloat = 8
    static let bottom: CGFloat = 24
    static let inset: CGFloat = 12
    static let row: CGFloat = 48
    static let iconGap: CGFloat = 10
    static let chevron: CGFloat = 14
    static let tile: CGFloat = 32
    static let tileInset: CGFloat = 8
}

struct OverviewScroll<Content: View>: View {
    var spacing: CGFloat = 0
    let says: String?
    let isLoading: Bool
    @ViewBuilder let content: Content
    @Environment(\.look) private var look

    var body: some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: spacing) {
                content
                if let says {
                    Text(says)
                        .font(.control)
                        .foregroundStyle(look.quiet)
                        .padding(.vertical, 8)
                }
                if isLoading { ProgressView().frame(maxWidth: .infinity, minHeight: OverviewLayout.row) }
            }
            .inOverviewColumn()
            .padding(.bottom, OverviewLayout.bottom)
        }
        .scrollDismissesKeyboard(.interactively)
    }
}

struct OverviewSection<Rows: View>: View {
    let title: String
    var count: Int?
    @ViewBuilder let rows: Rows

    var body: some View {
        VStack(alignment: .leading, spacing: OverviewLayout.underHeading) {
            OverviewHeading(title: title, count: count)
            OverviewCard { rows }
        }
    }
}

struct OverviewHeading: View {
    let title: String
    var count: Int?
    @Environment(\.look) private var look

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
            Text(title).font(.label).foregroundStyle(look.quiet)
            if let count {
                Text("\(count)").font(.note).monospacedDigit().foregroundStyle(look.faint)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isHeader)
    }
}

struct OverviewCard<Rows: View>: View {
    @ViewBuilder let rows: Rows

    var body: some View {
        Group(subviews: rows) { all in
            VStack(spacing: 0) {
                ForEach(Array(all.enumerated()), id: \.element.id) { at, row in
                    row.inOverviewCard(isFirst: at == 0, isLast: at == all.count - 1)
                }
            }
        }
    }
}

extension View {
    func inOverviewColumn() -> some View {
        frame(maxWidth: OverviewLayout.width)
            .frame(maxWidth: .infinity)
            .padding(.horizontal, Layout.margin)
            .padding(.top, OverviewLayout.top)
    }

    func inOverviewCard(isFirst: Bool, isLast: Bool) -> some View {
        modifier(InOverviewCard(isFirst: isFirst, isLast: isLast))
    }
}

private struct InOverviewCard: ViewModifier {
    let isFirst: Bool
    let isLast: Bool
    @Environment(\.look) private var look
    @Environment(\.displayScale) private var displayScale

    func body(content: Content) -> some View {
        let (top, bottom) = (isFirst ? Rounded.card : 0, isLast ? Rounded.card : 0)
        content
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(
                look.raise,
                in: UnevenRoundedRectangle(
                    topLeadingRadius: top, bottomLeadingRadius: bottom, bottomTrailingRadius: bottom, topTrailingRadius: top)
            )
            .overlay(alignment: .top) {
                if !isFirst {
                    Rectangle()
                        .fill(look.line.opacity(0.6))
                        .frame(height: 1 / max(displayScale, 1))
                        .padding(.horizontal, OverviewLayout.inset)
                        .allowsHitTesting(false)
                }
            }
    }
}

struct OverviewChevron: View {
    @Environment(\.look) private var look

    var body: some View {
        Icon(name: "chevron-right", size: OverviewLayout.chevron).foregroundStyle(look.faint)
    }
}

struct OverviewRowLabel: View {
    let icon: String
    let name: String
    var about = ""
    var note = ""
    var counts: [Int]?
    var isNew = false
    var hasFailed = false
    var isQuiet = false
    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: OverviewLayout.iconGap) {
            Icon(name: icon).foregroundStyle(look.quiet).frame(width: Size.markColumn)
            BesideOrBelow(spacing: 10, isApart: false) {
                Text(name)
                    .font(.sans(Size.body, isQuiet ? .regular : .medium))
                    .foregroundStyle(isQuiet ? look.quiet : look.text)
                    .lineLimitIfUsual()
            } second: {
                if !about.isEmpty { Text(about).font(.label).foregroundStyle(look.quiet).lineLimitIfUsual() }
            }
            .multilineTextAlignment(.leading)
            .frame(maxWidth: .infinity, alignment: .leading)
            HStack(spacing: 6) {
                if hasFailed { Circle().fill(look.failed).frame(width: 8, height: 8) }
                if isNew { Circle().fill(look.news).frame(width: 8, height: 8) }
                if !note.isEmpty { Text(note).font(.note).foregroundStyle(look.faint).lineLimit(1) }
                if let counts { Counts(of: counts).font(.mono(Size.note)) }
                OverviewChevron()
            }
            .fixedSize()
        }
        .padding(.horizontal, OverviewLayout.inset)
        .padding(.vertical, 6)
        .holdsText(OverviewLayout.row)
        .contentShape(Rectangle())
    }
}

struct OverviewRow: View {
    let icon: String
    let name: String
    var about = ""
    var note = ""
    var counts: [Int]?
    var isNew = false
    var hasFailed = false
    var isQuiet = false
    let action: () -> Void

    private var says: String {
        let changed = counts.map { "\($0[0]) added, \($0[1]) removed" }
        let all = [name, about, hasFailed ? "Failed" : "", isNew ? "New" : "", note, changed ?? ""]
        return all.filter { !$0.isEmpty }.joined(separator: ", ")
    }

    var body: some View {
        Button(action: action) {
            OverviewRowLabel(
                icon: icon, name: name, about: about, note: note, counts: counts,
                isNew: isNew, hasFailed: hasFailed, isQuiet: isQuiet)
        }
        .buttonStyle(Press())
        .accessibilityLabel(says)
        .named(name)
    }
}

struct SubthreadPanelRow: View {
    let row: SubthreadRowItem
    let turnIndex: Int
    let turnCount: Int
    let action: () -> Void
    @Environment(\.look) private var look

    private var asks: String? {
        guard row.group == "needs_you", let asks = row.asks, !asks.isEmpty else { return nil }
        return asks
    }

    private var isDone: Bool { row.group == "done" && row.state != .failed }

    private var said: String {
        [row.title, asks ?? "", row.says, row.age].filter { !$0.isEmpty }.joined(separator: ", ")
    }

    var body: some View {
        Button(action: action) {
            HStack(spacing: OverviewLayout.iconGap) {
                StateMark(
                    state: row.state,
                    working: row.working,
                    turnIndex: turnIndex,
                    turnCount: turnCount,
                    boxSize: Size.markColumn
                )
                VStack(alignment: .leading, spacing: 2) {
                    Text(row.title)
                        .font(.sans(Size.body, isDone ? .regular : .medium))
                        .foregroundStyle(isDone ? look.quiet : look.text)
                        .lineLimitIfUsual()
                    if let asks {
                        Text(asks)
                            .font(.label)
                            .foregroundStyle(look.quiet)
                            .lineLimitIfUsual(2)
                    }
                }
                .multilineTextAlignment(.leading)
                .frame(maxWidth: .infinity, alignment: .leading)
                HStack(spacing: 6) {
                    if let pr = row.pr { PullRequestIcon(pr: pr) }
                    if !row.age.isEmpty {
                        Text(row.age)
                            .font(.note)
                            .monospacedDigit()
                            .foregroundStyle(look.faint)
                            .lineLimit(1)
                    }
                    OverviewChevron()
                }
                .fixedSize()
            }
            .padding(.horizontal, OverviewLayout.inset)
            .padding(.vertical, 6)
            .holdsText(OverviewLayout.row)
            .contentShape(Rectangle())
        }
        .buttonStyle(Press())
        .accessibilityLabel(said)
        .named(row.title)
    }
}

struct ArtifactRow: View {
    let artifact: Overview.ListedArtifact
    let action: () -> Void
    @Environment(\.look) private var look

    private var isArchived: Bool { artifact.archived == true }
    private var hasErrors: Bool { artifact.hasErrors && !isArchived }

    private var about: String {
        let version = artifact.version.map { "v\($0)" } ?? ""
        let all = [hasErrors ? "Error" : "", isArchived ? "Archived" : "", artifact.scope, version, artifact.when]
        return all.filter { !$0.isEmpty }.joined(separator: " · ")
    }

    var body: some View {
        Button(action: action) {
            HStack(spacing: OverviewLayout.iconGap) {
                Icon(name: artifact.icon)
                    .foregroundStyle(isArchived ? look.faint : look.quiet)
                    .frame(width: OverviewLayout.tile, height: OverviewLayout.tile)
                    .background(look.raise2, in: RoundedRectangle(cornerRadius: Rounded.small))
                VStack(alignment: .leading, spacing: 1) {
                    Text(artifact.name)
                        .font(.sans(Size.body, .medium))
                        .foregroundStyle(isArchived ? look.faint : look.text)
                        .lineLimitIfUsual()
                    Text(about)
                        .font(.label)
                        .foregroundStyle(hasErrors ? look.failed : isArchived ? look.faint : look.quiet)
                        .lineLimitIfUsual()
                }
                .multilineTextAlignment(.leading)
                .frame(maxWidth: .infinity, alignment: .leading)
                OverviewChevron()
            }
            .padding(.leading, OverviewLayout.tileInset)
            .padding(.trailing, OverviewLayout.inset)
            .padding(.vertical, 5)
            .holdsText(OverviewLayout.row)
            .contentShape(Rectangle())
        }
        .buttonStyle(Press())
        .accessibilityLabel("\(artifact.name), \(about)")
        .named(artifact.name)
    }
}

struct ArchivedToggle: View {
    let count: Int
    @Binding var isOn: Bool
    @Environment(\.look) private var look

    var body: some View {
        Button { isOn.toggle() } label: {
            Text(isOn ? "Hide archived" : "Show archived (\(count))")
                .font(.label)
                .foregroundStyle(look.quiet)
                .padding(.bottom, OverviewLayout.underHeading)
                .holdsText(alignment: .bottom)
                .contentShape(Rectangle())
        }
        .buttonStyle(Press())
        .named("Archived artifacts")
    }
}
