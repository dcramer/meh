import SwiftUI

private struct Licenses: Decodable, Sendable {
    struct Group: Decodable, Sendable {
        let name: String
        let packages: [Package]
    }

    struct Package: Decodable, Sendable, Identifiable {
        let package: Int
        let name: String
        let version: String
        let license: String
        var id: Int { package }
    }

    let groups: [Group]
    let prompt: String

    @concurrent
    static func search(_ typed: String) async -> Licenses? {
        About.ask(["for": "licenses", "search": typed])
    }
}

private struct License: Decodable {
    let note: String?
    let texts: [String]

    static func of(_ package: Int) -> License? {
        About.ask(["for": "license", "package": package])
    }
}

struct LicensesScreen: View {
    let back: () -> Void
    @State private var typed = Shot.asked?.typed ?? ""
    @State private var open: [Int: License] = [:]
    @State private var found: Licenses?
    @Environment(\.column) private var column
    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 0) {
            TopBar(title: "Licenses", back: back) { EmptyView() }
            search
            ScrollView {
                if let found { list(found.groups) }
            }
            .scrollDismissesKeyboard(.immediately)
        }
        .background(look.ink)
        .task(id: typed) {
            let now = await Licenses.search(typed)
            guard !Task.isCancelled else { return }
            found = now
            ShotMarks.showsLicenses = true
        }
    }

    private var search: some View {
        HStack(spacing: 10) {
            Icon(name: "search").foregroundStyle(look.quiet)
            TextField("Search packages", text: $typed, prompt: Text(found?.prompt ?? "").foregroundStyle(look.quiet))
                .font(.control)
                .foregroundStyle(look.text)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .holdsText()
                .named("Search packages")
        }
        .padding(.horizontal, 12)
        .background(look.raise2, in: RoundedRectangle(cornerRadius: Rounded.control))
        .padding(.horizontal, column.margin)
        .padding(.top, 8)
        .padding(.bottom, 16)
        .frame(maxWidth: Layout.form)
    }

    private func list(_ groups: [Licenses.Group]) -> some View {
        LazyVStack(alignment: .leading, spacing: 2) {
            if groups.isEmpty { Text("No matches.").font(.control).foregroundStyle(look.quiet) }
            ForEach(groups, id: \.name) { group in
                Text(group.name)
                    .font(.heading)
                    .foregroundStyle(look.text)
                    .accessibilityAddTraits(.isHeader)
                    .padding(.top, 8)
                    .padding(.bottom, 10)
                ForEach(group.packages) { package in
                    row(package)
                        .clipShape(
                            shape(
                                isFirst: package.id == group.packages.first?.id,
                                isLast: package.id == group.packages.last?.id))
                }
                Color.clear.frame(height: 14)
            }
        }
        .padding(.horizontal, column.margin)
        .padding(.bottom, 24)
        .frame(maxWidth: Layout.form)
        .frame(maxWidth: .infinity)
    }

    private func row(_ package: Licenses.Package) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            PackageRow(package: package, isOpen: open[package.id] != nil) {
                open[package.id] = open[package.id] == nil ? License.of(package.id) : nil
            }
            if let license = open[package.id] { LicenseText(license: license) }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(look.panel)
    }

    private func shape(isFirst: Bool, isLast: Bool) -> UnevenRoundedRectangle {
        let top = isFirst ? Rounded.popup : 0
        let bottom = isLast ? Rounded.popup : 0
        return UnevenRoundedRectangle(
            topLeadingRadius: top, bottomLeadingRadius: bottom, bottomTrailingRadius: bottom, topTrailingRadius: top)
    }
}

private struct PackageRow: View {
    let package: Licenses.Package
    let isOpen: Bool
    let action: () -> Void
    @Environment(\.textScale) private var scale
    @Environment(\.look) private var look

    var body: some View {
        Button(action: action) {
            HStack(spacing: 10) {
                BesideOrBelow(spacing: 10, isApart: false) {
                    Text("\(Text(package.name).font(Lettering.sans(Size.control, .semibold).font(at: scale)).foregroundStyle(look.text))  \(package.version)")
                        .font(.control)
                        .multilineTextAlignment(.leading)
                        .frame(maxWidth: .infinity, alignment: .leading)
                } second: {
                    NoWider(than: scale.holds(120)) {
                        Text(package.license).font(.note).multilineTextAlignment(.trailing)
                    }
                }
                Icon(name: "chevron-right", size: 14)
                    .rotationEffect(.degrees(isOpen ? 90 : 0))
            }
            .foregroundStyle(look.quiet)
            .padding(.horizontal, 16)
            .padding(.vertical, 10)
            .frame(minHeight: 48)
            .contentShape(Rectangle())
        }
        .buttonStyle(Press())
        .accessibilityValue(isOpen ? "Open" : "Closed")
        .named(package.name)
    }
}

private struct NoWider: SwiftUI.Layout {
    let than: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: LayoutSubviews, cache: inout ()) -> CGSize {
        guard let words = subviews.first else { return .zero }
        let width = min(words.sizeThatFits(.unspecified).width, than)
        return CGSize(width: width, height: words.sizeThatFits(ProposedViewSize(width: width, height: nil)).height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: LayoutSubviews, cache: inout ()) {
        let edge = CGPoint(x: bounds.maxX, y: bounds.minY)
        subviews.first?.place(at: edge, anchor: .topTrailing, proposal: ProposedViewSize(bounds.size))
    }
}

private struct LicenseText: View {
    private static let line: CGFloat = 18

    let license: License
    @Environment(\.textScale) private var scale
    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 28) {
            if let note = license.note {
                Text(note).font(.control).foregroundStyle(look.text)
            }
            ForEach(license.texts.indices, id: \.self) { at in
                let paragraphs = license.texts[at].components(separatedBy: "\n\n")
                VStack(alignment: .leading, spacing: Self.line) {
                    ForEach(paragraphs.indices, id: \.self) { Text(paragraphs[$0]) }
                }
                .font(.note)
                .exactLineHeight(Self.line * scale.factor, font: Lettering.note.uiFont(at: scale))
                .foregroundStyle(look.quiet)
            }
        }
        .fixedSize(horizontal: false, vertical: true)
        .padding(.horizontal, 16)
        .padding(.top, 2)
        .padding(.bottom, 16)
    }
}
