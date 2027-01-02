import SwiftUI

struct ArtifactsSheet: View {
    let sheet: ThreadArtifactsSheet
    let choose: (Place) -> Void
    let onAction: (ArtifactMenuAction, ThreadArtifactItem) -> Void
    @State private var typed = ""
    @State private var showsArchived = false
    @State private var renaming: ThreadArtifactItem?
    @State private var editing: ArtifactSettingsTarget?
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private var archivedCount: Int {
        sheet.artifacts.filter(\.isArchived).count
    }

    private var listed: [ThreadArtifactItem] {
        showsArchived ? sheet.artifacts : sheet.artifacts.filter { !$0.isArchived }
    }

    private var showsSearch: Bool {
        listed.count > 8
    }

    private var filtered: [ThreadArtifactItem] {
        let wanted = showsSearch ? typed.trimmingCharacters(in: .whitespacesAndNewlines) : ""
        guard !wanted.isEmpty else { return listed }
        return listed.filter { $0.name.localizedStandardContains(wanted) }
    }

    var body: some View {
        VStack(spacing: 0) {
            Text(sheet.title.isEmpty ? "Artifacts" : sheet.title)
                .font(.barTitle)
                .foregroundStyle(look.text)
                .accessibilityAddTraits(.isHeader)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 16)
                .padding(.top, 20)
                .padding(.bottom, showsSearch ? 10 : 8)
            if showsSearch {
                TextField(
                    "Search artifacts",
                    text: $typed,
                    prompt: Text("Search artifacts").foregroundStyle(look.quiet)
                )
                .font(.control)
                .foregroundStyle(look.text)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .padding(.horizontal, 12)
                .holdsText()
                .typingGround()
                .named("Search artifacts")
                .padding(.horizontal, 16)
                .padding(.bottom, 8)
            }
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    if filtered.isEmpty {
                        Text("No matching artifacts")
                            .font(.control)
                            .foregroundStyle(look.quiet)
                            .padding(.horizontal, 16)
                            .padding(.vertical, 8)
                    }
                    ForEach(filtered) { item in
                        ArtifactsSheetRow(item: item) {
                            choose(.artifact(item.id, item.name))
                        } onAction: { action in
                            switch action {
                            case .rename: renaming = item
                            case .settings: editing = ArtifactSettingsTarget(id: item.id, name: item.name, icon: item.icon)
                            default: onAction(action, item)
                            }
                        }
                    }
                    if archivedCount > 0 {
                        Divider()
                            .padding(.horizontal, 16)
                            .padding(.vertical, 6)
                        Button {
                            showsArchived.toggle()
                        } label: {
                            HStack(spacing: 10) {
                                Icon(name: showsArchived ? "eye-off" : "archive", size: Size.markColumn)
                                    .foregroundStyle(look.quiet)
                                    .frame(width: Size.projectTile, height: Size.projectTile)
                                Text(showsArchived ? "Hide archived" : "Show archived (\(archivedCount))")
                                    .font(.control)
                                    .foregroundStyle(look.quiet)
                                Spacer(minLength: 0)
                            }
                            .padding(.horizontal, 16)
                            .frame(minHeight: 44)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(Press())
                    }
                }
                .padding(.bottom, 16)
            }
        }
        .background(look.pop.ignoresSafeArea())
        .presentationDetents([.medium, .large])
        .presentationDragIndicator(.visible)
        .onChange(of: showsSearch) { _, shown in
            if !shown { typed = "" }
        }
        .sheet(item: $renaming) { item in
            NameDialog(title: "Rename this artifact", action: "Rename", label: "Name", initial: item.name) { name in
                if name != item.name { gateway.artifact.rename(artifact: item.id, name: name) }
            }
        }
        .sheet(item: $editing) { item in
            ArtifactSettingsSheet(initialName: item.name, initialIcon: item.icon) { name, icon in
                gateway.artifact.update(artifact: item.id, name: name, icon: icon)
            }
        }
    }
}

private struct ArtifactsSheetRow: View {
    let item: ThreadArtifactItem
    let open: () -> Void
    let onAction: (ArtifactMenuAction) -> Void
    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 0) {
            Button(action: open) {
                HStack(spacing: 10) {
                    Icon(name: item.icon, size: Size.markColumn)
                        .foregroundStyle(item.isArchived ? look.faint : look.quiet)
                        .frame(width: Size.projectTile, height: Size.projectTile)
                    Text(item.name)
                        .font(.threadTitle)
                        .foregroundStyle(item.isArchived ? look.faint : look.text)
                        .lineLimitIfUsual()
                    Spacer(minLength: 4)
                    if item.isArchived {
                        Text("Archived")
                            .font(.note)
                            .foregroundStyle(look.faint)
                    } else if item.hasErrors {
                        Circle()
                            .fill(look.failed)
                            .frame(width: 6, height: 6)
                    }
                }
                .padding(.leading, 16)
                .padding(.trailing, 4)
                .frame(minHeight: 44)
                .contentShape(Rectangle())
            }
            .buttonStyle(Press())
            Menu {
                ArtifactMenu(menu: item.menu) { onAction($0) }
            } label: {
                Icon(name: "ellipsis", size: 14)
                    .foregroundStyle(look.faint)
                    .frame(width: 44, height: 44)
                    .contentShape(Rectangle())
            }
            .menuStyle(.button)
            .buttonStyle(Press())
            .accessibilityLabel("More for \(item.name)")
        }
        .contextMenu {
            ArtifactMenu(menu: item.menu) { onAction($0) }
        }
    }
}
