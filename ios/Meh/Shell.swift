import SwiftUI

enum Place: Hashable {
    case thread(String)
    case newThread
    case settings
    case nothing
}

struct Shell: View {
    let host: PageHost
    @State var sidebarOut: Bool
    @Binding var place: Place
    @State private var panel = false
    @GestureState private var pulled: CGFloat = 0
    @GestureState private var pushed: CGFloat = 0
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private let roomBeside: CGFloat = 56
    private let edge: CGFloat = 24

    var body: some View {
        GeometryReader { space in
            let width = max(space.size.width - roomBeside, 0)
            let shown = sidebarOut ? width + min(pulled, 0) : max(min(pulled, width), 0)
            ZStack(alignment: .leading) {
                main
                    .accessibilityHidden(sidebarOut || panel)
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
                .accessibilityHidden(shown == 0)
                .gesture(drag(width: width))
                Color.clear
                    .frame(width: edge)
                    .contentShape(Rectangle())
                    .gesture(drag(width: width))
                    .allowsHitTesting(!sidebarOut)
                look.deep
                    .opacity(panel ? (look.isDark ? 0.6 : 0.4) : 0)
                    .ignoresSafeArea()
                    .allowsHitTesting(panel)
                    .onTapGesture { panel = false }
                    .accessibilityHidden(true)
                if panel, case .thread(let thread) = place {
                    PanelSheet(thread: thread) { panel = false }
                        .frame(width: width)
                        .background(look.pop.ignoresSafeArea())
                        .overlay(alignment: .leading) {
                            Rectangle().fill(look.line).frame(width: 1).ignoresSafeArea()
                        }
                        .offset(x: roomBeside + max(pushed, 0))
                        .gesture(push(width: width))
                        .transition(.move(edge: .trailing))
                }
            }
        }
        .background(look.ink.ignoresSafeArea())
        .animation(Motion.usual, value: sidebarOut)
        .animation(Motion.usual, value: panel)
        .onChange(of: place) { _, now in
            panel = false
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
            if Shot.asked?.screen == .panel { panel = true }
        }
    }

    @ViewBuilder
    private var main: some View {
        switch place {
        case .thread(let thread):
            ThreadScreen(
                thread: thread, host: host,
                showSidebar: { slide(out: true) },
                showPanel: { panel = true },
                go: { place = .thread($0) })
        case .newThread:
            NewThreadScreen(showSidebar: { slide(out: true) }) { place = .thread($0) }
        case .settings:
            SettingsScreen(showSidebar: { slide(out: true) })
        case .nothing:
            Empty(showSidebar: { slide(out: true) }) { place = .newThread }
        }
    }

    private func slide(out: Bool) {
        UIApplication.shared.sendAction(#selector(UIResponder.resignFirstResponder), to: nil, from: nil, for: nil)
        sidebarOut = out
    }

    private func push(width: CGFloat) -> some Gesture {
        DragGesture(minimumDistance: 12)
            .updating($pushed) { moved, pushed, _ in pushed = moved.translation.width }
            .onEnded { moved in
                if moved.predictedEndTranslation.width > width / 3 { panel = false }
            }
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

struct TopBar<Trailing: View>: View {
    let title: String
    var note: String?
    let showSidebar: () -> Void
    @ViewBuilder var trailing: Trailing
    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 0) {
                IconButton(symbol: "sidebar.left", name: "Show the sidebar", action: showSidebar)
                VStack(alignment: .leading, spacing: 1) {
                    Text(title)
                        .font(.sans(Size.control, .semibold))
                        .foregroundStyle(look.text)
                        .lineLimit(1)
                    if let note {
                        Text(note)
                            .font(.note)
                            .foregroundStyle(look.quiet)
                            .lineLimit(1)
                    }
                }
                .accessibilityElement(children: .combine)
                .accessibilityAddTraits(.isHeader)
                Spacer(minLength: 0)
                trailing
            }
            .padding(.horizontal, 4)
            .frame(height: 52)
            Rectangle().fill(look.line).frame(height: 1)
        }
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
                Text(gateway.threads.isEmpty ? "No threads yet." : "Nothing needs you. Meh.")
                    .font(.custom(Face.slab, fixedSize: Size.title).weight(.heavy))
                    .foregroundStyle(look.text)
                PlainButton(words: "New thread", action: start)
            }
            Spacer()
        }
        .background(look.ink)
    }
}
