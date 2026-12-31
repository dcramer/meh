import SwiftUI

struct BesideButtons<Main: View, Panel: View>: View {
    let layout: Layout
    let edge: HorizontalEdge
    let keyboard: CGFloat
    let seen: [Step]
    @Binding var trail: Trail
    @Binding var listHidden: Bool
    @Binding var isLooking: Bool
    let showsPages: Bool
    let isPushed: Bool
    let panelIsDeep: Bool
    let go: (Place) -> Void
    let showPages: () -> Void
    let turnPanel: () -> Void
    let backToPanel: () -> Void
    @ViewBuilder let main: Main
    @ViewBuilder let panel: Panel
    @State private var barRoom: CGRect?
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    var body: some View {
        let side = SideLayout(layout, on: edge, shown: seen)
        let isList = side.shown == [.threads]
        ZStack(alignment: .topLeading) {
            SidePane(step: .threads, side: side, isTyping: layout.isTyping, isLooking: isLooking) {
                Sidebar(
                    place: isList ? .nothing : trail.place, form: side.isOpen ? .beside : .page, isLooking: $isLooking,
                    showsPages: showsPages, showPages: showPages, choose: go)
            }
            SidePane(step: .place, side: side, isTyping: layout.isTyping) {
                main
            }
            if trail.panel != nil {
                SidePane(step: .panel, side: side, isTyping: layout.isTyping) {
                    panel
                }
            }
            if !side.isOpen, !trail.isAtThreads { backStrip }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .environment(\.hasSideButtons, true)
        .animation(Motion.usual, value: side)
        .background((side.isOpen || isList ? look.rail : look.ink).ignoresSafeArea())
        .overlay {
            ZStack(alignment: .topLeading) {
                BarRoom(edge: edge, width: SideButtons.slot) { barRoom = $0 }.id(edge)
                if let barRoom {
                    let end = layout.isTyping
                        ? min(barRoom.maxY, keyboard - SideLayout.gap) : keyboard - side.bottomLine
                    SideButtons(
                        trail: trail, side: side, height: max(end - barRoom.minY, SideButtons.slot),
                        isTyping: layout.isTyping, isLooking: isLooking, showsPages: showsPages, act: act)
                        .offset(x: barRoom.minX, y: barRoom.minY)
                }
            }
            .ignoresSafeArea()
        }
    }

    private var backStrip: some View {
        EdgeStrip(height: gateway.looks.isHtml(trail.page) ? Size.bar : nil)
            .goesBack { if trail.last == .place, !trail.behind.isEmpty { backToPanel() } else { act(.back) } }
            .allowsHitTesting(trail.last == .panel ? !panelIsDeep : !isPushed)
    }

    private func act(_ what: SideButtons.Act) {
        Keyboard.dismiss()
        switch what {
        case .back: trail.back()
        case .list: listHidden.toggle()
        case .look: isLooking.toggle()
        case .panel: turnPanel()
        case .pages:
            isLooking = false
            showPages()
        case .go(let place): go(place)
        case .newSpace:
            isLooking = false
            gateway.openSpaceForm()
        }
    }
}
