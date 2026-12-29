import SwiftUI

struct AboveAndBelow<Main: View, Panel: View>: View {
    let layout: Layout
    let crease: ClosedRange<CGFloat>
    let trail: Trail
    @Binding var isLooking: Bool
    let showsPages: Bool
    let go: (Place) -> Void
    let showPages: () -> Void
    @ViewBuilder let main: Main
    @ViewBuilder let panel: Panel
    @Environment(\.look) private var look

    var body: some View {
        let room = layout.room
        VStack(spacing: 0) {
            main
                .frame(height: max(crease.lowerBound - SideLayout.besideCrease - room.top, 0))
                .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
                .padding(.top, room.top)
                .padding(.bottom, crease.upperBound - crease.lowerBound + SideLayout.besideCrease * 2)
            Group {
                if trail.panel != nil {
                    panel
                        .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
                } else {
                    Sidebar(
                        place: trail.place, form: .drawer, isLooking: $isLooking, showsPages: showsPages,
                        showPages: showPages, choose: go)
                }
            }
            .padding(.bottom, room.bottom)
        }
        .environment(\.column, .within(layout.size.width - room.leading - room.trailing))
        .padding(.leading, room.leading)
        .padding(.trailing, room.trailing)
        .ignoresSafeArea(isLooking ? [] : .keyboard, edges: .bottom)
        .background(look.rail.ignoresSafeArea())
    }
}
