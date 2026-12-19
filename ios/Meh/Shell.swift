import SwiftUI

enum Place: Hashable {
    case thread(String)
    case newThread
    case usage
    case settings
    case notifications
    case nothing
}

struct Layout {
    static let sidebar: CGFloat = 280
    static let readable: CGFloat = 320
    static let roomBeside: CGFloat = 56
    static let margin: CGFloat = 16
    static let form: CGFloat = 640
    static let narrow: CGFloat = 440

    let size: CGSize
    let seam: Seam?

    var hasColumns: Bool { size.width >= Self.sidebar + Self.readable }
    var sidebarWidth: CGFloat { seam?.from ?? Self.sidebar }
    var gap: CGFloat { max((seam?.to ?? 0) - (seam?.from ?? 0), 1) }
}

extension EnvironmentValues {
    @Entry var sidebarIsBeside = false
    @Entry var column = Column.narrow
    @Entry var sidebarIsOver = false
}

struct Shell: View {
    let host: PageHost
    let acts: Acts
    @State var sidebarOut: Bool
    @Binding var place: Place
    @GestureState private var pulled: CGFloat = 0
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private let edge = Layout.margin

    var body: some View {
        GeometryReader { space in
            let layout = Layout(size: space.size, seam: Platform.seam(in: space))
            Group {
                if layout.hasColumns {
                    columns(layout)
                } else {
                    drawer(width: max(space.size.width - Layout.roomBeside, 0))
                }
            }
            .onChange(of: Notifications.shared.wanted, initial: true) { _, wanted in
                guard let wanted else { return }
                Notifications.shared.wanted = nil
                place = wanted
                if !layout.hasColumns { slide(out: false) }
            }
        }
        .background(look.ink.ignoresSafeArea())
        .modifier(Asking(acts: acts))
        .environment(acts)
        .onChange(of: acts.left) { place = .newThread }
        .animation(Motion.usual, value: sidebarOut)
        .onChange(of: place) { _, now in
            if case .thread(let thread) = now {
                gateway.open = thread
                gateway.tell(["ask": "open", "thread": thread])
            } else {
                gateway.open = nil
                gateway.tell(["ask": "close"])
            }
        }
        .onAppear {
            if case .thread(let thread) = place {
                gateway.open = thread
                gateway.tell(["ask": "open", "thread": thread])
            }
        }
    }

    private func drawer(width: CGFloat) -> some View {
        let shown = sidebarOut ? width + min(pulled, 0) : max(min(pulled, width), 0)
        return ZStack(alignment: .leading) {
            main { slide(out: true) }
                .environment(\.sidebarIsOver, sidebarOut)
                .accessibilityHidden(sidebarOut)
            look.deep
                .opacity((look.isDark ? 0.6 : 0.4) * shown / max(width, 1))
                .ignoresSafeArea()
                .allowsHitTesting(sidebarOut)
                .onTapGesture { slide(out: false) }
                .accessibilityHidden(true)
            Sidebar(place: place) { chosen in
                place = chosen
                slide(out: false)
            }
            .frame(width: width)
            .background(look.rail.ignoresSafeArea())
            .offset(x: shown - width)
            .environment(\.isOutOfSight, shown == 0)
            .accessibilityHidden(shown == 0)
            .simultaneousGesture(drag(width: width))
            pullStrip(width: width)
        }
        .onChange(of: sidebarOut, initial: true) { gateway.tell(["ask": "covered", "on": sidebarOut]) }
    }

    private func columns(_ layout: Layout) -> some View {
        HStack(spacing: 0) {
            if sidebarOut {
                Sidebar(place: place) { chosen in place = chosen }
                    .frame(width: layout.sidebarWidth)
                    .background(look.rail.ignoresSafeArea())
                    .simultaneousGesture(drag(width: layout.sidebarWidth))
                    .transition(.move(edge: .leading))
                look.ink
                    .frame(width: layout.gap)
                    .ignoresSafeArea()
            }
            ZStack(alignment: .leading) {
                main { slide(out: !sidebarOut) }
                    .environment(\.sidebarIsBeside, sidebarOut)
                pullStrip(width: layout.sidebarWidth)
            }
        }
        .onAppear { gateway.tell(["ask": "covered", "on": false]) }
    }

    private func pullStrip(width: CGFloat) -> some View {
        Color.clear
            .frame(width: edge)
            .contentShape(Rectangle())
            .gesture(drag(width: width))
            .allowsHitTesting(!sidebarOut)
            .accessibilityHidden(true)
    }

    private func main(showSidebar: @escaping () -> Void) -> some View {
        Group {
            switch place {
            case .thread(let thread):
                ThreadScreen(
                    thread: thread, host: host,
                    showSidebar: showSidebar,
                    go: { place = .thread($0) })
            case .newThread:
                NewThreadScreen(showSidebar: showSidebar) { place = .thread($0) }
            case .usage:
                UsageScreen(showSidebar: showSidebar)
            case .settings:
                SettingsScreen(showSidebar: showSidebar)
            case .notifications:
                NotificationsScreen(showSidebar: showSidebar) { place = .thread($0) }
            case .nothing:
                Empty(showSidebar: showSidebar) { place = .newThread }
            }
        }
    }

    private func slide(out: Bool) {
        UIApplication.shared.sendAction(#selector(UIResponder.resignFirstResponder), to: nil, from: nil, for: nil)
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

struct TopBarDevice {
    let icon: String
    let name: String
}

struct TopBar<Trailing: View>: View {
    let title: String
    var note: String?
    var device: TopBarDevice?
    var back: (() -> Void)?
    let showSidebar: () -> Void
    @ViewBuilder var trailing: Trailing
    @Environment(\.look) private var look
    @Environment(\.sidebarIsBeside) private var sidebarIsBeside

    var body: some View {
        HStack(spacing: 0) {
            if let back {
                IconButton(icon: "chevron-left", name: "Back", action: back)
            } else {
                IconButton(
                    icon: "panel-left", name: sidebarIsBeside ? "Hide the sidebar" : "Show the sidebar",
                    action: showSidebar)
            }
            VStack(alignment: .leading, spacing: 1) {
                Text(title)
                    .font(.heading)
                    .foregroundStyle(look.text)
                    .lineLimit(1)
                if let note {
                    HStack(spacing: 10) {
                        Text(note).lineLimit(1)
                        if let device {
                            HStack(spacing: 5) {
                                Icon(name: device.icon, size: 12)
                                Text(device.name).lineLimit(1)
                            }
                        }
                    }
                    .font(.note)
                    .foregroundStyle(look.quiet)
                }
            }
            .accessibilityElement(children: .combine)
            .accessibilityAddTraits(.isHeader)
            Spacer(minLength: 0)
            trailing
        }
        .padding(.horizontal, 4)
        .frame(height: 52)
    }
}

struct Empty: View {
    let showSidebar: () -> Void
    let start: () -> Void
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 0) {
            TopBar(title: "", showSidebar: showSidebar) { EmptyView() }
            Spacer()
            VStack(spacing: 14) {
                Text(gateway.threads.isEmpty ? "No threads yet." : gateway.allQuiet)
                    .font(.custom(Face.slab, fixedSize: Size.title).weight(.heavy))
                    .foregroundStyle(look.text)
                    .multilineTextAlignment(.center)
                    .padding(.horizontal, 24)
                PlainButton(words: "New thread", action: start)
            }
            Spacer()
        }
        .background(look.ink)
    }
}
