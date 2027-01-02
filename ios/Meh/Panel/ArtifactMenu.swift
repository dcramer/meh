import SwiftUI

extension ArtifactMenuAction {
    var command: [String: Any]? {
        switch self {
        case .pin(let pinned): ["do": "pin", "pinned": pinned]
        case .moveTo(let thread): ["do": "move", "thread": thread]
        case .archive: ["do": "archive"]
        case .restore: ["do": "restore"]
        case .open, .ask, .rename, .settings, .showHistory, .viewSource, .exportHtml, .reload, .pauseInspection,
            .resumeInspection, .delete, .openExtension, .openThread, .submenu:
            nil
        }
    }
}

struct ArtifactMenu: View {
    let menu: [[ArtifactMenuItem]]
    let run: (ArtifactMenuAction) -> Void

    var body: some View {
        ForEach(Array(menu.enumerated()), id: \.offset) { at, group in
            if at > 0 { Divider() }
            ForEach(group, id: \.self) { item in
                if case .submenu(let inside) = item.action {
                    Menu {
                        ArtifactMenu(menu: inside, run: run)
                    } label: {
                        label(of: item)
                    }
                    .named(item.name)
                } else {
                    Button(role: item.isDestructive ? .destructive : nil) {
                        run(item.action)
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
