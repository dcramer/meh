import SwiftUI

@MainActor
@Observable
final class RowDrag {
    nonisolated static let space = "sidebar rows"

    private(set) var row: String?
    private(set) var before: String?
    private(set) var offset: CGFloat = 0
    @ObservationIgnored var frames: [String: CGRect] = [:]
    @ObservationIgnored private var section: SidebarSection?
    @ObservationIgnored private var grabbedAt: CGFloat = 0
    @ObservationIgnored private var finger: CGFloat = 0

    func rows(of section: SidebarSection) -> [SidebarRow] {
        guard let dragged = section.rows.first(where: { $0.id == row }) else { return section.rows }
        var rows = section.rows.filter { $0.id != row }
        rows.insert(dragged, at: rows.firstIndex { $0.id == before } ?? rows.count)
        return rows
    }

    func begin(_ row: String, in section: SidebarSection, at finger: CGFloat) {
        guard let frame = frames[row] else { return }
        (self.row, self.section, grabbedAt) = (row, section, finger - frame.minY)
        move(to: finger)
    }

    func move(to finger: CGFloat) {
        guard let row, let section, let start = section.rows.compactMap({ frames[$0.id]?.minY }).min() else { return }
        self.finger = finger
        var below = section.rows.filter { $0.id != row }[...]
        let top = min(max(finger - grabbedAt, start), start + below.map(height).reduce(0, +))
        var slot = start
        while let next = below.first, top > slot + height(next) / 2 {
            slot += height(next)
            below.removeFirst()
        }
        offset = top - slot
        if before != below.first?.id { before = below.first?.id }
    }

    func drop(in gateway: Gateway) {
        guard let section, let item = section.rows.first(where: { $0.id == row })?.item else { return cancel() }
        let below: Any = section.rows.first { $0.id == before }?.item ?? NSNull()
        if let index = gateway.sections.firstIndex(where: { $0.id == section.id }) {
            gateway.sections[index].rows = rows(of: section)
        }
        cancel()
        gateway.tell(["ask": "drop_in_sidebar", "item": item, "section": section.id, "before": below])
    }

    func cancel() {
        guard row != nil else { return }
        withAnimation(UIAccessibility.isReduceMotionEnabled ? nil : Motion.quick) {
            (row, before, section, offset) = (nil, nil, nil, 0)
        }
    }

    func update(_ sections: [SidebarSection]) {
        guard let row else { return }
        section = sections.first { $0.id == section?.id && $0.rows.contains { $0.id == row && $0.canMove } }
        if section == nil { cancel() } else { move(to: finger) }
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
                if isDragged {
                    RoundedRectangle(cornerRadius: Rounded.control).fill(look.raise3).padding(.top, Size.betweenThreads)
                }
            }
            .offset(y: isDragged ? drag.offset : 0)
            .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(RowDrag.space)) } action: { drag.frames[id] = $0 }
            .follows(drag.before, isDragged ? nil : Motion.usual)
            .zIndex(isDragged ? 1 : 0)
    }
}
