import SwiftUI

struct Drawer<Main: View, Panel: View>: View {
    let layout: Layout
    @Binding var trail: Trail
    @Binding var isLooking: Bool
    let isPushed: Bool
    let go: (Place) -> Void
    @ViewBuilder let main: Main
    @ViewBuilder let panel: Panel
    @GestureState private var pulled: CGFloat = 0
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private var width: CGFloat { max(layout.size.width - Layout.roomBeside, 0) }

    private var hasPanel: Binding<Bool> {
        Binding(get: { trail.panel != nil }, set: { if !$0, trail.panel != nil { trail.back() } })
    }

    var body: some View {
        let isOut = trail.isAtThreads
        let shown = isOut ? width + min(pulled, 0) : max(min(pulled, width), 0)
        ZStack(alignment: .leading) {
            main
                .environment(\.showSidebar, .sliding($trail))
                .accessibilityHidden(isOut)
            look.deep
                .opacity((look.isDark ? 0.6 : 0.4) * shown / max(width, 1))
                .ignoresSafeArea()
                .allowsHitTesting(isOut)
                .onTapGesture { slideAway() }
                .accessibilityHidden(true)
            Sidebar(place: trail.place, form: .drawer, isLooking: $isLooking, choose: go)
                .frame(width: width)
                .background(look.rail.ignoresSafeArea())
                .offset(x: shown - width)
                .environment(\.isOutOfSight, shown == 0)
                .accessibilityHidden(shown == 0)
                .simultaneousGesture(drag)
            EdgeStrip()
                .gesture(drag)
                .allowsHitTesting(!trail.isAtThreads && !isPushed)
        }
        .environment(\.column, .within(layout.size.width))
        .safeAreaPadding(.top, layout.room.top)
        .safeAreaPadding(.bottom, layout.bottom)
        .background(look.ink.ignoresSafeArea())
        .sheet(isPresented: hasPanel) {
            if trail.panel != nil {
                panel
                    .environment(gateway)
                    .presentationDetents([.large])
                    .presentationDragIndicator(.visible)
            }
        }
    }

    private func slideAway() {
        Keyboard.dismiss()
        trail.stay()
    }

    private var drag: some Gesture {
        DragGesture(minimumDistance: 12)
            .updating($pulled) { moved, pulled, _ in pulled = moved.translation.width }
            .onEnded { moved in
                let far = moved.predictedEndTranslation.width
                if trail.isAtThreads, far < -width / 3 { slideAway() }
                if !trail.isAtThreads, far > width / 3 { ShowSidebar.sliding($trail)() }
            }
    }
}
