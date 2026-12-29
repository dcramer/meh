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
        PageScreen(looking: $trail.page, number: number, again: again, back: back) { trail.openFromPage($0) }
            .id(number)
            .environment(\.isCovered, isCovered || trail.hasPageBehind)
    }

    private func again() {
        if let onScreen { gateway.looks.shows(onScreen, in: pages, again: true) }
    }

    private func back() {
        Keyboard.dismiss()
        trail.backInPage()
    }
}

private struct PageScreen: View {
    @Binding var looking: Looking?
    let number: Int
    let again: () -> Void
    let back: (() -> Void)?
    let open: (String) -> Void
    @Environment(Gateway.self) private var gateway
    @Environment(\.column) private var column
    @Environment(\.look) private var look
    @Environment(\.hasSideButtons) private var hasSideButtons

    var body: some View {
        LooksAt(looking: $looking, number: number, again: again, open: open, inset: column.margin) { _, shown, on in
            TopBar(title: shown?.title ?? "", note: shown?.subtitle, back: back, backToThreads: true) {
                if !hasSideButtons, let place = looking?.on, let page = gateway.page(for: place) {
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
