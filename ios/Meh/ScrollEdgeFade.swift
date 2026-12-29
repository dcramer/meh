import SwiftUI

extension View {
    func fadesWhereCut(_ edges: Edge.Set, over length: CGFloat) -> some View {
        modifier(FadesWhereCut(edges: edges, length: length))
    }
}

private struct FadesWhereCut: ViewModifier {
    let edges: Edge.Set
    let length: CGFloat
    @State private var cut: Edge.Set = [.bottom, .trailing]

    func body(content: Content) -> some View {
        content
            .onScrollGeometryChange(for: Edge.Set.self) { its in
                let (at, room, all) = (its.contentOffset, its.containerSize, its.contentSize)
                var cut = Edge.Set()
                if at.y > 1 { cut.insert(.top) }
                if at.x > 1 { cut.insert(.leading) }
                if at.y + room.height < all.height - 1 { cut.insert(.bottom) }
                if at.x + room.width < all.width - 1 { cut.insert(.trailing) }
                return cut
            } action: { cut = $1 }
            .mask {
                HStack(spacing: 0) {
                    fade(.leading, from: .trailing, to: .leading).frame(width: edges.contains(.leading) ? length : 0)
                    VStack(spacing: 0) {
                        fade(.top, from: .bottom, to: .top).frame(height: edges.contains(.top) ? length : 0)
                        Color.black
                        fade(.bottom, from: .top, to: .bottom).frame(height: edges.contains(.bottom) ? length : 0)
                    }
                    fade(.trailing, from: .leading, to: .trailing).frame(width: edges.contains(.trailing) ? length : 0)
                }
            }
    }

    private func fade(_ edge: Edge.Set, from: UnitPoint, to: UnitPoint) -> some View {
        LinearGradient(colors: [.black, cut.contains(edge) ? .clear : .black], startPoint: from, endPoint: to)
    }
}
