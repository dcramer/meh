import SwiftUI

struct ThemeRow: View {
    @AppStorage("theme") private var chosen = Theme.system
    @State private var isChoosing = false
    @Environment(\.look) private var look

    var body: some View {
        Button {
            isChoosing = true
        } label: {
            Panel {
                HStack(spacing: 14) {
                    ThemeMark(theme: chosen)
                        .frame(width: 24)
                    BesideOrBelow(spacing: 14, least: 8) {
                        Text("Theme")
                            .font(.sans(Size.control, .semibold))
                            .foregroundStyle(look.text)
                    } second: {
                        Text(chosen.name)
                            .font(.control)
                            .foregroundStyle(look.quiet)
                            .lineLimit(1)
                    }
                    Icon(name: "chevron-right", size: 14)
                        .foregroundStyle(look.quiet)
                }
            }
        }
        .buttonStyle(Press())
        .accessibilityElement(children: .combine)
        .accessibilityLabel("Theme")
        .accessibilityValue(chosen.name)
        .named("Theme")
        .sheet(isPresented: $isChoosing) { Themes(chosen: $chosen) }
    }
}

private struct Themes: View {
    @Binding var chosen: Theme
    @State private var typed = ""
    @Environment(\.look) private var look
    @Environment(\.dismiss) private var dismiss

    private static let dark = Theme.allCases.filter { $0 != .system && Look.of($0, .dark).isDark }
    private static let light = Theme.allCases.filter { !Look.of($0, .dark).isDark }

    private var groups: [(name: String, themes: [Theme])] {
        let wanted = typed.trimmingCharacters(in: .whitespaces)
        let all = [("", [Theme.system]), ("Dark", Self.dark), ("Light", Self.light)]
        if wanted.isEmpty { return all }
        return all.map { name, themes in
            (name, themes.filter { "\($0.name) \(name)".localizedStandardContains(wanted) })
        }
        .filter { !$0.1.isEmpty }
    }

    var body: some View {
        VStack(spacing: 0) {
            TextField("Search themes", text: $typed, prompt: Text("Search themes").foregroundStyle(look.quiet))
                .font(.control)
                .foregroundStyle(look.text)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .padding(.horizontal, 12)
                .holdsText()
                .background(look.raise3, in: RoundedRectangle(cornerRadius: Rounded.control))
                .named("Search themes")
                .padding(.horizontal, 16)
                .padding(.top, 24)
                .padding(.bottom, 8)
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    if groups.isEmpty {
                        Text("No matches.").font(.control).foregroundStyle(look.quiet).padding(8)
                    }
                    ForEach(groups, id: \.name) { group in
                        if !group.name.isEmpty {
                            Text(group.name)
                                .font(.sans(Size.note, .semibold))
                                .foregroundStyle(look.quiet)
                                .accessibilityAddTraits(.isHeader)
                                .padding(.horizontal, 8)
                                .padding(.top, 12)
                                .padding(.bottom, 4)
                        }
                        ForEach(group.themes) { row($0) }
                    }
                }
                .padding(.horizontal, 8)
                .padding(.bottom, 16)
            }
        }
        .background(look.pop.ignoresSafeArea())
        .presentationDetents([.medium, .large])
        .presentationDragIndicator(.visible)
    }

    private func row(_ theme: Theme) -> some View {
        let isChosen = theme == chosen
        return Button {
            chosen = theme
            dismiss()
        } label: {
            HStack(spacing: 12) {
                Picture(theme: theme).frame(width: 58, height: 36)
                Text(theme.name)
                    .font(.sans(Size.control, isChosen ? .semibold : .regular))
                    .foregroundStyle(look.text)
                    .multilineTextAlignment(.leading)
                    .lineLimitIfUsual()
                Spacer(minLength: 0)
                Dots(theme: theme, ground: isChosen ? look.raise3 : look.pop)
                Icon(name: "check", size: 14).foregroundStyle(look.quiet).opacity(isChosen ? 1 : 0)
            }
            .padding(.horizontal, 8)
            .holdsText(52)
            .background(isChosen ? look.raise3 : .clear, in: RoundedRectangle(cornerRadius: Rounded.control))
            .contentShape(Rectangle())
        }
        .buttonStyle(Press())
        .accessibilityLabel(theme.name)
        .accessibilityAddTraits(isChosen ? .isSelected : [])
        .named(theme.name)
    }
}

private struct Dots: View {
    let theme: Theme
    let ground: Color
    @Environment(\.look) private var look

    var body: some View {
        let its = Look.of(theme, look.isDark ? .dark : .light)
        let colours = [its.failed, its.needsYou, its.open, its.news, its.added, its.merged]
        HStack(spacing: -5) {
            ForEach(Array(colours.enumerated()), id: \.offset) { _, colour in
                Circle().fill(colour).padding(2).background(ground, in: Circle()).frame(width: 15, height: 15)
            }
        }
        .accessibilityHidden(true)
    }
}

private struct ThemeMark: View {
    let theme: Theme
    @Environment(\.look) private var look

    var body: some View {
        let dark = Look.of(theme, .dark)
        let light = Look.of(theme, .light)
        ZStack {
            if theme == .system {
                HStack(spacing: 0) {
                    dark.ink
                    light.ink
                }
            } else {
                dark.ink
            }
        }
        .frame(width: 18, height: 18)
        .clipShape(Circle())
        .overlay(Circle().stroke(look.quiet.opacity(0.45), lineWidth: 1))
        .accessibilityHidden(true)
    }
}

private struct Picture: View {
    let theme: Theme

    var body: some View {
        HStack(spacing: 0) {
            SmallWindow(look: .of(theme, .dark))
            if theme == .system { SmallWindow(look: .of(theme, .light)) }
        }
        .clipShape(RoundedRectangle(cornerRadius: Rounded.control))
        .accessibilityHidden(true)
    }
}

private struct SmallWindow: View {
    let look: Look

    var body: some View {
        GeometryReader { window in
            let sidebar = window.size.width * 0.28
            HStack(spacing: 0) {
                Icon(name: "meh-face", size: 10)
                    .foregroundStyle(look.text)
                    .padding(.top, 5)
                    .frame(width: sidebar, height: window.size.height, alignment: .top)
                GeometryReader { page in
                    VStack(alignment: .leading, spacing: 4) {
                        line(look.text, page.size.width * 0.55)
                        line(look.quiet, page.size.width * 0.85)
                        line(look.needsYou, page.size.width * 0.4)
                    }
                }
                .padding(5)
                .background(look.ink, in: RoundedRectangle(cornerRadius: Rounded.control - 2))
                .padding([.vertical, .trailing], 2)
            }
        }
        .background(look.rail)
    }

    private func line(_ colour: Color, _ width: CGFloat) -> some View {
        RoundedRectangle(cornerRadius: 2).fill(colour).frame(width: width, height: 3)
    }
}
