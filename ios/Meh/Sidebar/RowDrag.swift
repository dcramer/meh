import SwiftUI

@MainActor
@Observable
final class RowDrag {
    nonisolated static let space = "sidebar rows"

    private(set) var row: String?
    private(set) var before: String?
    private(set) var over: String?
    private(set) var offset: CGFloat = 0
    @ObservationIgnored var frames: [String: CGRect] = [:]
    @ObservationIgnored private var section: SidebarSection?
    @ObservationIgnored private var spaces: [SidebarRow] = []
    @ObservationIgnored private var grabbedAt: CGFloat = 0
    @ObservationIgnored private var finger: CGFloat = 0
    @ObservationIgnored private var isInList = true

    func rows(of section: SidebarSection) -> [SidebarRow] {
        guard let dragged = section.rows.first(where: { $0.id == row && $0.canMove }) else { return section.rows }
        var rows = section.rows.filter { $0.id != row }
        rows.insert(dragged, at: rows.firstIndex { $0.id == before } ?? rows.count)
        return rows
    }

    func isRaised(_ id: String) -> Bool { id == row || id == over }

    func begin(_ row: String, in sections: [SidebarSection], at finger: CGFloat) {
        guard let frame = frames[row] else { return }
        (self.row, self.finger, isInList, grabbedAt) = (row, finger, true, finger - frame.minY)
        update(sections)
    }

    func move(to finger: CGFloat, isInList: Bool) {
        guard let row, let section, let dragged = section.rows.first(where: { $0.id == row }),
            let start = section.rows.compactMap({ frames[$0.id]?.minY }).min()
        else { return }
        (self.finger, self.isInList) = (finger, isInList)
        let space = spaces.first { frames[$0.id].map { ($0.minY..<$0.maxY).contains(finger) } ?? false }
        let hovered = isInList ? space?.id : nil
        if over != hovered { over = hovered }
        var below = section.rows.filter { $0.id != row }[...]
        let place = frames[row]?.minY ?? start
        let end = dragged.canMove ? start + below.map(height).reduce(0, +) : place
        let top = min(max(finger - grabbedAt, spaces.isEmpty ? start : -.infinity), end)
        guard dragged.canMove else {
            offset = top - place
            return
        }
        var slot = start
        while let next = below.first, top > slot + height(next) / 2 {
            slot += height(next)
            below.removeFirst()
        }
        offset = top - slot
        if before != below.first?.id { before = below.first?.id }
    }

    func drop(in gateway: Gateway) {
        guard let section, let dragged = section.rows.first(where: { $0.id == row }), let item = dragged.item else {
            return cancel()
        }
        let index = gateway.sections.firstIndex { $0.id == section.id }
        if let space = spaces.first(where: { $0.id == over }) {
            if let index { gateway.sections[index].rows.removeAll { $0.id == row } }
            cancel()
            return gateway.tell(["ask": "drop_on_space", "thread": dragged.thread, "space": space.thread])
        }
        let below: Any = section.rows.first { $0.id == before }?.item ?? NSNull()
        if let index { gateway.sections[index].rows = rows(of: section) }
        cancel()
        gateway.tell(["ask": "drop_in_sidebar", "item": item, "section": section.id, "before": below])
    }

    func cancel() {
        guard row != nil else { return }
        withAnimation(UIAccessibility.isReduceMotionEnabled ? nil : Motion.quick) {
            (row, before, over, section, offset) = (nil, nil, nil, nil, 0)
        }
    }

    func update(_ sections: [SidebarSection]) {
        guard let row else { return }
        section = sections.first { $0.rows.contains { $0.id == row && $0.canDrag } }
        guard let dragged = section?.rows.first(where: { $0.id == row }) else { return cancel() }
        spaces = sections.flatMap(\.rows).filter { dragged.adopters?.contains($0.thread) == true }
        move(to: finger, isInList: isInList)
    }

    private func height(_ row: SidebarRow) -> CGFloat {
        frames[row.id]?.height ?? self.row.flatMap { frames[$0]?.height } ?? 0
    }
}

struct DraggableRow: ViewModifier {
    let id: String
    let drag: RowDrag
    @Environment(\.look) private var look

    func body(content: Content) -> some View {
        let isDragged = drag.row == id
        content
            .background {
                if drag.isRaised(id) {
                    RoundedRectangle(cornerRadius: Rounded.control).fill(look.raise3).padding(.top, Size.betweenThreads)
                }
            }
            .opacity(isDragged && drag.over != nil ? 0 : 1)
            .offset(y: isDragged ? drag.offset : 0)
            .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(RowDrag.space)) } action: { drag.frames[id] = $0 }
            .follows(drag.before, isDragged ? nil : Motion.usual)
            .zIndex(isDragged ? 1 : 0)
    }
}
