import SwiftUI

private struct Credits: Decodable {
    struct Star: Decodable {
        let icon: String
        let name: String
        let by: String
    }

    struct Crew: Decodable {
        let job: String
        let projects: [String]
        let by: String
    }

    struct Garment: Decodable {
        let name: String
        let by: String
        let cloth: [Cloth]
    }

    struct Lettering: Decodable {
        let name: String
        let by: String
        let isSlab: Bool
    }

    struct Columns: Decodable {
        let from: CGFloat
        let crew: Int
        let wardrobe: Int
    }

    let headline: [String]
    let thanks: String
    let starring: [Star]
    let crew: [Crew]
    let wardrobe: [Garment]
    let shirt: ShirtSize
    let rail: Dye
    let lettering: [Lettering]
    let allLicenses: String
    let columns: [Columns]
}

private struct SeenIn: Equatable {
    let theme: Theme
    let isDark: Bool
}

struct CreditsScreen: View {
    private static let widest: CGFloat = 600
    private static let headlineOnOneLine: CGFloat = 496

    let back: () -> Void
    let openLicenses: () -> Void
    @State private var all: Credits?
    @Environment(\.column) private var column
    @Environment(\.look) private var look
    @Environment(\.textScale) private var scale
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(spacing: 0) {
            TopBar(title: "Credits", back: back) { EmptyView() }
            GeometryReader { space in
                let room = min(min(space.size.width, Layout.form) - 2 * column.margin, Self.widest)
                ScrollView {
                    if let all, let columns = all.columns.last(where: { $0.from <= room / max(scale.factor, 1) }) {
                        page(all, columns, room)
                            .frame(width: room)
                            .padding(.vertical, Layout.margin)
                            .frame(maxWidth: .infinity)
                    }
                }
            }
        }
        .background(look.ink)
        .onChange(of: SeenIn(theme: theme, isDark: look.isDark), initial: true) { _, now in
            all = About.ask(["for": "credits", "theme": now.theme.rawValue, "dark": now.isDark])
        }
    }

    private func page(_ all: Credits, _ columns: Credits.Columns, _ room: CGFloat) -> some View {
        VStack(spacing: 0) {
            Icon(name: "meh-face", size: 44).foregroundStyle(look.text)
            Headline(all: all.headline, isOnOneLine: room >= Self.headlineOnOneLine * scale.factor)
                .padding(.top, 16)
                .padding(.bottom, 8)
            Text(all.thanks).font(.control).foregroundStyle(look.quiet).multilineTextAlignment(.center)
            Section(name: "Starring")
            AFew(all: all.starring) { star in
                Icon(name: star.icon, size: 26).foregroundStyle(look.text)
                Words(star.name, .work).padding(.top, 8)
                Words(star.by, .maker, isQuiet: true)
            }
            Section(name: "Crew")
            Rows(all: all.crew, inARow: columns.crew, between: 24, gutter: 12) { crew in
                Words(crew.job, .job, isQuiet: true).padding(.bottom, 2)
                ForEach(crew.projects, id: \.self) { Words($0, .work) }
                Words(crew.by, .maker, isQuiet: true).padding(.top, 1)
            }
            Section(name: "Wardrobe")
            Rows(all: all.wardrobe, inARow: columns.wardrobe, between: 20, gutter: 0) { garment in
                Shirt(cloth: garment.cloth, size: all.shirt)
                Words(garment.name, .work).padding(.top, 6)
                Words(garment.by, .maker, isQuiet: true).frame(minHeight: 17)
            } behind: {
                Rail(all: all)
            }
            Section(name: "Lettering")
            AFew(all: all.lettering) { face in
                Words(face.name, face.isSlab ? .slab(26) : .sans(28, .semibold))
                    .exactLineHeight(36 * scale.factor)
                    .offset(y: face.isSlab ? 2 : 0)
                Words(face.by, .maker, isQuiet: true).padding(.top, 4)
            }
            Button(action: openLicenses) {
                HStack(spacing: 6) {
                    Text(all.allLicenses)
                        .font(.sans(Size.control, .semibold))
                        .foregroundStyle(look.text)
                        .multilineTextAlignment(.center)
                    Icon(name: "chevron-right", size: 14).foregroundStyle(look.quiet)
                }
                .frame(minHeight: Size.row)
                .contentShape(Rectangle())
            }
            .buttonStyle(Press())
            .named("All licenses")
            .padding(.top, 32)
        }
    }
}

private extension Lettering {
    static let job = sans(12, .medium)
    static let work = sans(14, .semibold)
    static let maker = sans(13)

    static func slab(_ size: CGFloat) -> Lettering { name(size, tight: 0.03) }
}

private struct Words: View {
    let words: String
    let lettering: Lettering
    let isQuiet: Bool
    @Environment(\.look) private var look

    init(_ words: String, _ lettering: Lettering, isQuiet: Bool = false) {
        self.words = words
        self.lettering = lettering
        self.isQuiet = isQuiet
    }

    var body: some View {
        Text(words)
            .font(lettering)
            .foregroundStyle(isQuiet ? look.quiet : look.text)
            .multilineTextAlignment(.center)
            .fixedSize(horizontal: false, vertical: true)
    }
}

private struct Headline: View {
    private static let size: CGFloat = 32
    private static let line: CGFloat = 38

    let all: [String]
    let isOnOneLine: Bool
    @Environment(\.textScale) private var scale

    private var closer: CGFloat {
        Self.line * scale.factor - Lettering.slab(Self.size).uiFont(at: scale).lineHeight
    }

    var body: some View {
        VStack(spacing: closer) {
            ForEach(isOnOneLine ? [all.joined(separator: " ")] : all, id: \.self) { Words($0, .slab(Self.size)) }
        }
        .lineSpacing(max(closer, 0))
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(all.joined(separator: " "))
        .accessibilityAddTraits(.isHeader)
    }
}

private struct Section: View {
    let name: String

    var body: some View {
        Words(name, .name(16, tight: 0.02))
            .accessibilityAddTraits(.isHeader)
            .padding(.top, 40)
            .padding(.bottom, 18)
    }
}

private struct AFew<One, Shown: View>: View {
    private static var widest: CGFloat { 380 }

    let all: [One]
    @ViewBuilder let one: (One) -> Shown
    @Environment(\.textScale) private var scale

    var body: some View {
        Group {
            if scale.isLarge {
                ViewThatFits(in: .horizontal) {
                    beside
                    Rows(all: all, inARow: 1, between: 24, gutter: 0, one: one)
                }
            } else {
                beside
            }
        }
        .frame(maxWidth: Self.widest)
    }

    private var beside: some View { Rows(all: all, inARow: max(all.count, 1), between: 0, gutter: 8, one: one) }
}

private struct Rows<One, Shown: View, Behind: View>: View {
    let all: [One]
    let inARow: Int
    let between: CGFloat
    let gutter: CGFloat
    @ViewBuilder let one: (One) -> Shown
    @ViewBuilder let behind: () -> Behind

    var body: some View {
        VStack(spacing: between) {
            ForEach(Array(stride(from: 0, to: all.count, by: inARow)), id: \.self) { first in
                HStack(alignment: .top, spacing: gutter) {
                    ForEach(first..<min(first + inARow, all.count), id: \.self) { at in
                        VStack(spacing: 0) { one(all[at]) }
                            .frame(minWidth: 0, maxWidth: .infinity)
                            .accessibilityElement(children: .combine)
                    }
                }
                .background(alignment: .top) { behind() }
            }
        }
    }
}

extension Rows where Behind == EmptyView {
    init(
        all: [One], inARow: Int, between: CGFloat, gutter: CGFloat, @ViewBuilder one: @escaping (One) -> Shown
    ) {
        self.init(all: all, inARow: inARow, between: between, gutter: gutter, one: one) { EmptyView() }
    }
}

private struct Rail: View {
    private static let thick: CGFloat = 2

    let all: Credits

    var body: some View {
        RoundedRectangle(cornerRadius: 1)
            .fill(all.rail.color)
            .frame(height: Self.thick)
            .padding(.top, all.shirt.rail - Self.thick / 2)
            .accessibilityHidden(true)
    }
}
