import SwiftUI

struct ArtifactMenuItem: Codable, Hashable, Sendable {
    struct Command: Codable, Hashable, Sendable {
        let `do`: String
        let pinned: Bool?
        let thread: String?
    }

    let name: String
    let icon: String
    let danger: Bool?
    let command: Command?
    let opens: String?
    let `extension`: String?
    let thread: String?
    let inside: [[ArtifactMenuItem]]?
}

struct ArtifactMenu: View {
    let menu: [[ArtifactMenuItem]]
    let run: (ArtifactMenuItem) -> Void

    var body: some View {
        ForEach(Array(menu.enumerated()), id: \.offset) { at, group in
            if at > 0 { Divider() }
            ForEach(group, id: \.self) { item in
                if let inside = item.inside {
                    Menu {
                        ArtifactMenu(menu: inside, run: run)
                    } label: {
                        label(of: item)
                    }
                    .named(item.name)
                } else {
                    Button(role: item.danger == true ? .destructive : nil) {
                        run(item)
                    } label: {
                        label(of: item)
                    }
                    .named(item.name)
                }
            }
        }
    }

    @ViewBuilder
    private func label(of item: ArtifactMenuItem) -> some View {
        Text(item.name)
        Drawings.shared.inMenu(item.icon)
    }
}
