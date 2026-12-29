import SwiftUI

struct Columns<Main: View, Panel: View>: View {
    let layout: Layout
    let seen: [Step]
    @Binding var trail: Trail
    @Binding var listHidden: Bool
    @Binding var isLooking: Bool
    let showsPages: Bool
    let go: (Place) -> Void
    let showPages: () -> Void
    @ViewBuilder let main: Main
    @ViewBuilder let panel: Panel
    @Environment(\.look) private var look

    var body: some View {
        let room = layout.room
        let hasPanel = seen.contains(.panel)
        let hasList = seen.contains(.threads)
        let hasMain = seen.contains(.place)
        let column = Column.within(layout.sheetWidth(sidebarOut: hasList, hasPanel: hasPanel))
        HStack(spacing: 0) {
            if hasList {
                Sidebar(
                    place: trail.place, form: .column(hide: hideList), isLooking: $isLooking, showsPages: showsPages,
                    showPages: showPages, choose: go)
                    .environment(\.bottomLine, column.besideGround)
                    .frame(width: layout.sidebarWidth)
                    .padding(.leading, room.leading)
                    .padding(.top, room.top)
                    .padding(.bottom, room.bottom)
                    .ignoresSafeArea(isLooking ? [] : .keyboard, edges: .bottom)
                    .transition(.move(edge: .leading))
            }
            if hasMain {
                main
                    .environment(
                        \.showSidebar,
                        hasList ? nil : .asColumn(
                            hidden: $listHidden,
                            closingPanelOf: hasPanel && layout.mostColumns == 2 ? $trail : nil))
                    .environment(\.column, column)
                    .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
                    .padding(.leading, hasList ? Layout.gap : room.leading)
                    .padding(.top, room.top)
                    .padding(.trailing, hasPanel ? 0 : room.trailing)
                    .padding(.bottom, layout.bottom)
            }
            if hasPanel {
                panel
                    .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
                    .padding(.leading, hasMain || hasList ? Layout.gap : room.leading)
                    .padding(.top, room.top)
                    .padding(.trailing, room.trailing)
                    .padding(.bottom, layout.bottom)
            }
        }
        .background(look.rail.ignoresSafeArea())
    }

    private func hideList() {
        Keyboard.dismiss()
        listHidden = true
    }
}
