import SwiftUI

@MainActor
@Observable
final class PickMenu {
    private(set) var pick: PanelPick?
    private(set) var below = CGRect.zero
    @ObservationIgnored private var chooses: (PickLine) -> Void = { _ in }

    func opens(_ pick: PanelPick, below: CGRect, chooses: @escaping (PickLine) -> Void) {
        (self.below, self.chooses, self.pick) = (below, chooses, pick)
    }

    func takes(_ line: PickLine) {
        let chooses = chooses
        close()
        chooses(line)
    }

    func close() {
        (pick, chooses) = (nil, { _ in })
    }
}

extension PanelPick {
    fileprivate var hasSearch: Bool { lines.count > 8 }

    fileprivate func fitsSegmented(in width: CGFloat, scale: TextScale) -> Bool {
        guard isSegmented, width > 0, !lines.isEmpty else { return false }
        let charWidth = scale.holds(9.2)
        let pad = scale.holds(16)
        let maxSegment = lines.map { CGFloat($0.name.count) * charWidth + pad }.max() ?? 0
        let needed = maxSegment * CGFloat(lines.count) + CGFloat(max(lines.count - 1, 0)) * 2 + 6
        return needed <= width
    }
}

private struct SegmentedPickControl: View {
    let on: OnPanel
    let pick: PanelPick
    @State private var pending: String?
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private var isBlocked: Bool { gateway.looks.clicking == on.place }

    var body: some View {
        HStack(spacing: 2) {
            ForEach(Array(pick.lines.enumerated()), id: \.offset) { _, line in
                let active = pending.map { $0 == line.opens } ?? line.isChosen
                Button {
                    guard !isBlocked else { return }
                    let opens = line.opens ?? ""
                    if pending == nil, line.isChosen, !on.hasFailed { return }
                    pending = opens
                    on.pick(opens)
                } label: {
                    Text(line.name)
                        .font(active ? .sans(Size.control, .semibold) : .control)
                        .foregroundStyle(active ? look.text : look.quiet)
                        .lineLimit(1)
                        .frame(maxWidth: .infinity)
                        .frame(minHeight: Size.row)
                        .background(
                            active ? (look.isDark ? look.raise2 : look.ink) : .clear,
                            in: RoundedRectangle(cornerRadius: Rounded.control)
                        )
                        .contentShape(Rectangle())
                }
                .buttonStyle(Press())
                .disabled(isBlocked)
                .accessibilityLabel("\(pick.label): \(line.name)")
                .accessibilityAddTraits(active ? .isSelected : [])
                .named(line.name)
            }
        }
        .padding(3)
        .background(look.panel, in: RoundedRectangle(cornerRadius: Rounded.card))
        .onChange(of: pick) { _, _ in pending = nil }
        .onChange(of: on.hasFailed) { _, failed in if failed { pending = nil } }
    }
}

private struct PickButton: View {
    let on: OnPanel
    let pick: PanelPick
    @State private var its = CGRect.zero
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private var isOff: Bool { (pick.lines.contains { $0.does != nil } && on.waits) || gateway.looks.clicking == on.place }

    var body: some View {
        Button(action: opens) {
            HStack(spacing: 8) {
                Text(pick.says).font(.control).foregroundStyle(look.text).lineLimit(1)
                Spacer(minLength: 0)
                Icon(name: "chevron-down", size: 14).foregroundStyle(look.quiet)
            }
            .padding(.leading, 14)
            .padding(.trailing, 10)
            .frame(maxWidth: .infinity)
            .holdsText()
            .background(look.button, in: RoundedRectangle(cornerRadius: Rounded.control))
        }
        .buttonStyle(Press())
        .disabled(isOff)
        .accessibilityLabel(pick.label)
        .accessibilityValue(pick.says)
        .named(pick.label)
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .global) } action: { now in
            its = now
            if pick.hasSearch, ShotMarks.taps("pick") { opens() }
        }
    }

    private func opens() {
        Keyboard.dismiss()
        on.menu.opens(pick, below: its) { on.chooses($0, through: gateway) }
    }
}

struct PickRow: View {
    let on: OnPanel
    let picks: [PanelPick]
    @State private var availableWidth: CGFloat = 0
    @Environment(\.textScale) private var scale

    var body: some View {
        let segmented = picks.filter { $0.fitsSegmented(in: availableWidth, scale: scale) }
        let dropdowns = picks.filter { !$0.fitsSegmented(in: availableWidth, scale: scale) }
        VStack(alignment: .leading, spacing: 8) {
            ForEach(Array(segmented.enumerated()), id: \.offset) { _, pick in
                SegmentedPickControl(on: on, pick: pick)
            }
            if !dropdowns.isEmpty {
                SideBySide(spacing: 8) {
                    ForEach(Array(dropdowns.enumerated()), id: \.offset) { _, pick in
                        PickButton(on: on, pick: pick)
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .onGeometryChange(for: CGFloat.self, of: \.size.width) { availableWidth = $0 }
    }
}

struct PanelPickView: View {
    let on: OnPanel
    let pick: PanelPick
    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(pick.label).accessibilityHidden(true)
            PickButton(on: on, pick: pick)
            if let detail = pick.detail { Text(detail).fixedSize(horizontal: false, vertical: true) }
        }
        .font(.label)
        .foregroundStyle(look.quiet)
    }
}

struct OpenPick: View {
    let menu: PickMenu
    var veilReach: CGFloat = 0
    @Environment(\.look) private var look

    var body: some View {
        ZStack {
            if let pick = menu.pick {
                Button(action: menu.close) {
                    look.ink.opacity(0.6).contentShape(Rectangle())
                }
                .buttonStyle(Press(whenPressed: 1))
                .padding(-veilReach)
                .ignoresSafeArea()
                .keyboardShortcut(.cancelAction)
                .accessibilityLabel("Close the menu")
                .named("Close the menu")
                .transition(.opacity)
                GeometryReader { space in PickCard(menu: menu, pick: pick, room: space.frame(in: .global)) }
                    .transition(.opacity.combined(with: .scale(scale: 0.96, anchor: .top)))
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityAddTraits(menu.pick == nil ? [] : .isModal)
        .accessibilityAction(.escape, menu.close)
        .follows(menu.pick != nil, Motion.quick)
    }
}

private struct PickCard: View {
    private static let edge: CGFloat = 12
    private static let around: CGFloat = 6
    private static let gap: CGFloat = 8
    private static let most: CGFloat = 420

    let menu: PickMenu
    let pick: PanelPick
    let room: CGRect
    @State private var typed = ""
    @Environment(\.textScale) private var scale
    @Environment(\.look) private var look

    private var shown: [PickLine] {
        let typed = typed.trimmingCharacters(in: .whitespacesAndNewlines)
        return typed.isEmpty ? pick.lines : pick.lines.filter { $0.name.localizedCaseInsensitiveContains(typed) }
    }

    private var height: CGFloat {
        let search = pick.hasSearch ? scale.holds(Size.row) + Self.around : 0
        let all = CGFloat(max(shown.count, 1)) * scale.holds(ChoiceRow.height) + search + Self.around * 2
        return min(all, scale.holds(Self.most), max(room.height - Self.edge * 2, 0))
    }

    var body: some View {
        let width = min(scale.holds(270), room.width - Self.edge * 2)
        let left = max(min(menu.below.minX - room.minX, room.width - width - Self.edge), Self.edge)
        let top = max(min(menu.below.maxY - room.minY + Self.gap, room.height - height - Self.edge), Self.edge)
        VStack(spacing: Self.around) {
            if pick.hasSearch { FilterField(words: "Search", typed: $typed, hasIcon: true) }
            if shown.isEmpty {
                Text("No matches")
                    .font(.threadTitle)
                    .foregroundStyle(look.quiet)
                    .padding(.horizontal, 12)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .holdsText(ChoiceRow.height)
            }
            ScrollView {
                LazyVStack(spacing: 0) {
                    ForEach(Array(shown.enumerated()), id: \.offset) { _, line in
                        ChoiceRow(line: line, ground: look.buttonPointedAt) {
                            Keyboard.dismiss()
                            menu.takes(line)
                        }
                    }
                }
            }
            .scrollBounceBehavior(.basedOnSize)
        }
        .padding(Self.around)
        .frame(width: width, height: height, alignment: .top)
        .background(look.pop, in: RoundedRectangle(cornerRadius: Rounded.popup))
        .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
        .outlined(RoundedRectangle(cornerRadius: Rounded.popup))
        .offset(x: left, y: top)
    }
}
