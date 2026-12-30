import SwiftUI

struct PageStack<Thread: View>: View {
    @Binding var trail: Trail
    @ViewBuilder let thread: (String) -> Thread
    @State private var pages = UUID()
    @Environment(Gateway.self) private var gateway
    @Environment(\.isCovered) private var isCovered

    private var onScreen: Looks.OnScreen? {
        guard case .page = trail.place else { return nil }
        return trail.page.map { .look(Looks.Asked(looking: $0)) }
    }

    var body: some View {
        NavigationStack(path: $trail.abovePage) {
            if let first = trail.page?.steps.first {
                screen(first.number)
                    .nativeStackRoot(depth: trail.abovePage.count)
                    .navigationDestination(for: AbovePage.self) { above in
                        Group {
                            switch above {
                            case .step(let number): screen(number, back: back)
                            case .thread(let id): thread(id)
                            }
                        }
                        .nativePushDestination()
                    }
            }
        }
        .modifier(FollowsLooks(looking: $trail.page, onScreen: onScreen, pages: pages) { trail.place = .newThread })
    }

    private func screen(_ number: Int, back: (() -> Void)? = nil) -> some View {
        let currentGateway = gateway
        let currentScreen = onScreen
        let currentPages = pages
        return PageScreen(
            looking: $trail.page,
            number: number,
            again: again,
            reload: reload,
            refresh: { await refreshPage(gateway: currentGateway, onScreen: currentScreen, pages: currentPages, number: number) },
            back: back
        ) { trail.openFromPage($0) }
            .id(number)
            .environment(\.isCovered, isCovered || trail.hasPageBehind)
    }

    private func again() {
        if let onScreen { gateway.looks.shows(onScreen, in: pages, again: true) }
    }

    private func reload() {
        if let onScreen { gateway.looks.shows(onScreen, in: pages, reload: true) }
    }

    private func back() {
        Keyboard.dismiss()
        trail.backInPage()
    }
}

@MainActor
private func refreshPage(gateway: Gateway, onScreen: Looks.OnScreen?, pages: UUID, number: Int) async {
    let before = gateway.looks.look(number)
    if let onScreen { gateway.looks.shows(onScreen, in: pages, reload: true) }
    var started = false
    for tick in 0..<300 {
        try? await Task.sleep(for: .milliseconds(50))
        let current = gateway.looks.look(number)
        let reloading = current?.isReloading ?? false
        if reloading {
            started = true
        } else if started || current != before || tick >= 5 {
            break
        }
    }
}

private struct PageScreen: View {
    @Binding var looking: Looking?
    let number: Int
    let again: () -> Void
    let reload: () -> Void
    let refresh: @Sendable () async -> Void
    let back: (() -> Void)?
    let open: (String) -> Void
    @Environment(Gateway.self) private var gateway
    @Environment(\.column) private var column
    @Environment(\.look) private var look
    @Environment(\.hasSideButtons) private var hasSideButtons

    var body: some View {
        LooksAt(looking: $looking, number: number, again: again, refresh: refresh, open: open, inset: column.margin) { step, shown, on in
            let note = step.fromPage.map { "From \($0)" } ?? shown?.subtitle
            let isNativeLoaded = shown?.html != true && (shown?.view != nil || shown?.trouble != nil)
            TopBar(title: shown?.title ?? "", note: note, back: back, backToThreads: true) {
                HStack(spacing: 4) {
                    if isNativeLoaded {
                        if let updatedMs = shown?.updatedMs {
                            UpdatedLabel(updatedMs: updatedMs, fallback: shown?.updated)
                        }
                        ReloadIconButton(isReloading: shown?.isReloading == true, action: reload)
                    }
                    if !hasSideButtons, let place = looking?.place(for: step), let page = gateway.page(for: place) {
                        let actionName = page.isPinned ? "Unpin" : "Pin"
                        IconButton(
                            icon: page.isPinned ? "pinned" : "pin",
                            name: actionName,
                            says: "\(actionName) \(page.name)",
                            isOn: page.isPinned
                        ) {
                            gateway.pinPage(extension: page.extensionId, page: page.page, pinned: !page.isPinned)
                        }
                    }
                }
            }
            if let picks = shown?.picks, !picks.isEmpty {
                PickRow(on: on, picks: picks)
                    .padding(.horizontal, column.margin)
                    .padding(.top, 4)
                    .padding(.bottom, 8)
                    .frame(maxWidth: Layout.form)
            }
        }
        .background(look.ink)
    }
}

private struct UpdatedLabel: View {
    let updatedMs: UInt64
    let fallback: String?
    @Environment(\.look) private var look

    var body: some View {
        TimelineView(.periodic(from: .now, by: 30)) { context in
            let nowMs = UInt64(max(context.date.timeIntervalSince1970 * 1000, 0))
            Text(formatUpdated(updatedMs: updatedMs, nowMs: nowMs))
                .font(.note)
                .foregroundStyle(look.quiet)
                .lineLimit(1)
        }
    }
}

private struct ReloadIconButton: View {
    let isReloading: Bool
    let action: () -> Void
    @Environment(\.look) private var look
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        Button(action: action) {
            Group {
                if isReloading && !reduceMotion && !Motion.still {
                    TimelineView(.animation(minimumInterval: 1.0 / 30.0)) { context in
                        let elapsed = max((context.date.timeIntervalSinceReferenceDate - Motion.ringEpoch) * 1000, 0)
                        let degrees = (elapsed.truncatingRemainder(dividingBy: 1050) / 1050) * 360
                        Icon(name: "rotate-cw", size: Size.iconAlone)
                            .foregroundStyle(look.quiet)
                            .rotationEffect(.degrees(degrees))
                    }
                } else {
                    Icon(name: "rotate-cw", size: Size.iconAlone)
                        .foregroundStyle(look.quiet)
                }
            }
            .frame(width: Size.row, height: Size.row)
            .contentShape(Rectangle())
        }
        .buttonStyle(Press())
        .disabled(isReloading)
        .accessibilityLabel("Reload")
        .named("Reload")
    }
}

private func formatUpdated(updatedMs: UInt64, nowMs: UInt64) -> String {
    let past = nowMs > updatedMs ? nowMs - updatedMs : 0
    if past < 60_000 {
        return "Updated just now"
    } else if past < 3_600_000 {
        return "Updated \(past / 60_000)m ago"
    } else if past < 86_400_000 {
        return "Updated \(past / 3_600_000)h ago"
    } else {
        return "Updated \(past / 86_400_000)d ago"
    }
}
