import SwiftUI
import UIKit

struct Drawer<Main: View, Panel: View>: View {
    let layout: Layout
    @Binding var trail: Trail
    @Binding var isLooking: Bool
    let showsPages: Bool
    let isPushed: Bool
    let go: (Place) -> Void
    let showPages: () -> Void
    let backToPanel: () -> Void
    @ViewBuilder let main: Main
    @ViewBuilder let panel: Panel
    @State private var pulled: CGFloat = 0
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private var width: CGFloat { layout.size.width }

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
                .accessibilityHidden(true)
            Sidebar(
                place: trail.place, form: .drawer, isLooking: $isLooking, showsPages: showsPages,
                showPages: showPages, choose: go)
                .frame(width: width)
                .background(look.rail.ignoresSafeArea())
                .offset(x: shown - width - layout.reserved.leading * (1 - shown / max(width, 1)))
                .environment(\.isOutOfSight, shown == 0)
                .accessibilityHidden(shown == 0)
                .gesture(dismissPan)
            Group {
                if trail.behind.isEmpty {
                    EdgeStrip(height: gateway.looks.isHtml(trail.page) ? Size.bar : nil).gesture(openDrag)
                } else {
                    EdgeStrip().goesBack(backToPanel)
                }
            }
            .allowsHitTesting(!trail.isAtThreads && !isPushed)
        }
        .environment(\.column, .within(layout.size.width))
        .safeAreaPadding(.top, layout.room.top)
        .safeAreaPadding(.bottom, layout.bottom)
        .background(look.ink.ignoresSafeArea())
        .sheet(isPresented: hasPanel) {
            panel
                .environment(gateway)
                .presentationDetents([.large])
                .presentationDragIndicator(.hidden)
        }
    }

    private var dismissPan: DismissPan {
        DismissPan(isEnabled: trail.isAtThreads) { moved in
            pulled = min(moved, 0)
        } ended: { moved, speed in
            let far = moved + speed * 0.2
            if trail.isAtThreads, far < -width / 3 {
                Keyboard.dismiss()
                withAnimation(Motion.usual) {
                    pulled = 0
                    trail.stay()
                }
            } else {
                withAnimation(Motion.usual) { pulled = 0 }
            }
        }
    }

    private var openDrag: some Gesture {
        DragGesture(minimumDistance: 12)
            .onChanged { moved in
                guard !trail.isAtThreads, !isPushed else { return }
                let dx = moved.translation.width
                let dy = moved.translation.height
                if pulled > 0 || (dx > 0 && dx > abs(dy) * 1.5) {
                    pulled = max(dx, 0)
                }
            }
            .onEnded { moved in
                let far = moved.predictedEndTranslation.width
                if !trail.isAtThreads, pulled > 0, far > width / 3 {
                    withAnimation(Motion.usual) {
                        pulled = 0
                        ShowSidebar.sliding($trail)()
                    }
                } else {
                    withAnimation(Motion.usual) { pulled = 0 }
                }
            }
    }
}

private struct DismissPan: UIGestureRecognizerRepresentable {
    let isEnabled: Bool
    let changed: (CGFloat) -> Void
    let ended: (CGFloat, CGFloat) -> Void

    func makeCoordinator(converter: CoordinateSpaceConverter) -> Coordinator {
        Coordinator()
    }

    func makeUIGestureRecognizer(context: Context) -> UIPanGestureRecognizer {
        let pan = UIPanGestureRecognizer()
        pan.maximumNumberOfTouches = 1
        pan.isEnabled = isEnabled
        pan.delegate = context.coordinator
        return pan
    }

    func updateUIGestureRecognizer(_ recognizer: UIPanGestureRecognizer, context: Context) {
        recognizer.isEnabled = isEnabled
    }

    func handleUIGestureRecognizerAction(_ recognizer: UIPanGestureRecognizer, context: Context) {
        let moved = recognizer.translation(in: nil).x
        switch recognizer.state {
        case .began, .changed:
            changed(moved)
        case .ended:
            ended(moved, recognizer.velocity(in: nil).x)
        case .cancelled, .failed:
            ended(0, 0)
        default:
            break
        }
    }

    @MainActor
    final class Coordinator: NSObject, UIGestureRecognizerDelegate {
        func gestureRecognizerShouldBegin(_ gestureRecognizer: UIGestureRecognizer) -> Bool {
            guard let pan = gestureRecognizer as? UIPanGestureRecognizer else { return false }
            let speed = pan.velocity(in: nil)
            let move = hypot(speed.x, speed.y) > 1 ? speed : pan.translation(in: nil)
            return move.x < 0 && abs(move.x) > abs(move.y) * 1.5
        }

        func gestureRecognizer(
            _ gestureRecognizer: UIGestureRecognizer,
            shouldRecognizeSimultaneouslyWith otherGestureRecognizer: UIGestureRecognizer
        ) -> Bool {
            false
        }

        func gestureRecognizer(
            _ gestureRecognizer: UIGestureRecognizer,
            shouldBeRequiredToFailBy otherGestureRecognizer: UIGestureRecognizer
        ) -> Bool {
            (otherGestureRecognizer.view as? UIScrollView)?.panGestureRecognizer === otherGestureRecognizer
        }
    }
}
