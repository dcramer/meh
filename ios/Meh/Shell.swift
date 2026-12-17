import SwiftUI

struct Shell: View {
    @State var sidebarOut: Bool
    @State private var open = Sample.open.thread.id
    @GestureState private var pulled: CGFloat = 0
    @Environment(\.look) private var look

    private let roomBeside: CGFloat = 56
    private let edge: CGFloat = 24

    var body: some View {
        GeometryReader { space in
            let width = max(space.size.width - roomBeside, 0)
            let shown = sidebarOut ? width + min(pulled, 0) : max(min(pulled, width), 0)
            ZStack(alignment: .leading) {
                ThreadScreen(conversation: Sample.open) { slide(out: true) }
                    .accessibilityHidden(sidebarOut)
                look.deep
                    .opacity(look.isDark ? 0.6 * shown / max(width, 1) : 0.4 * shown / max(width, 1))
                    .ignoresSafeArea()
                    .allowsHitTesting(sidebarOut)
                    .onTapGesture { slide(out: false) }
                    .accessibilityHidden(true)
                Sidebar(sections: Sample.sections, open: open) { chosen in
                    open = chosen
                    slide(out: false)
                }
                .frame(width: width)
                .background(look.rail.ignoresSafeArea())
                .offset(x: shown - width)
                .gesture(drag(width: width))
                Color.clear
                    .frame(width: edge)
                    .contentShape(Rectangle())
                    .gesture(drag(width: width))
                    .allowsHitTesting(!sidebarOut)
            }
        }
        .background(look.ink.ignoresSafeArea())
        .animation(Motion.usual, value: sidebarOut)
    }

    private func slide(out: Bool) {
        sidebarOut = out
    }

    private func drag(width: CGFloat) -> some Gesture {
        DragGesture(minimumDistance: 12)
            .updating($pulled) { moved, pulled, _ in pulled = moved.translation.width }
            .onEnded { moved in
                let far = moved.predictedEndTranslation.width
                if sidebarOut, far < -width / 3 { slide(out: false) }
                if !sidebarOut, far > width / 3 { slide(out: true) }
            }
    }
}
