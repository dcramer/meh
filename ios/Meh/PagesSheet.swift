import SwiftUI

struct PagesSheet: View {
    let choose: (Place) -> Void
    @State private var typed = ""
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private var showsSearch: Bool { gateway.allPagesCount > 8 }

    private var groups: [SidebarPageGroup] {
        let wanted = showsSearch ? typed.trimmingCharacters(in: .whitespacesAndNewlines) : ""
        guard !wanted.isEmpty else { return gateway.pageGroups }
        return gateway.pageGroups.compactMap { group in
            let matches = group.pages.filter { page in
                let hay = [page.name, page.by ?? "", group.name].joined(separator: " ")
                return hay.localizedStandardContains(wanted)
            }
            return matches.isEmpty ? nil : SidebarPageGroup(name: group.name, pages: matches)
        }
    }

    private var globalArtifacts: [GlobalArtifact] {
        let wanted = showsSearch ? typed.trimmingCharacters(in: .whitespacesAndNewlines) : ""
        guard !wanted.isEmpty else { return gateway.globalArtifacts }
        return gateway.globalArtifacts.filter { item in
            item.name.localizedStandardContains(wanted) || "global artifacts".localizedStandardContains(wanted)
        }
    }

    var body: some View {
        VStack(spacing: 0) {
            Text("Pages")
                .font(.barTitle)
                .foregroundStyle(look.text)
                .accessibilityAddTraits(.isHeader)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 16)
                .padding(.top, 20)
                .padding(.bottom, showsSearch ? 10 : 8)
            if showsSearch {
                TextField("Search pages", text: $typed, prompt: Text("Search pages").foregroundStyle(look.quiet))
                    .font(.control)
                    .foregroundStyle(look.text)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .padding(.horizontal, 12)
                    .holdsText()
                    .background(look.raise3, in: RoundedRectangle(cornerRadius: Rounded.control))
                    .named("Search pages")
                    .padding(.horizontal, 16)
                    .padding(.bottom, 8)
            }
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    if groups.isEmpty && globalArtifacts.isEmpty {
                        Text("No matches.")
                            .font(.control)
                            .foregroundStyle(look.quiet)
                            .padding(.horizontal, 16)
                            .padding(.vertical, 8)
                    }
                    ForEach(Array(groups.enumerated()), id: \.element.id) { index, group in
                        Text(group.name)
                            .font(.sans(Size.note, .semibold))
                            .foregroundStyle(look.quiet)
                            .accessibilityAddTraits(.isHeader)
                            .padding(.horizontal, 16)
                            .padding(.top, index == 0 ? 4 : 14)
                            .padding(.bottom, 4)
                        ForEach(group.pages) { page in
                            PagesSheetRow(page: page) {
                                choose(.page(page.place))
                            } onTogglePin: {
                                gateway.pinPage(extension: page.extensionId, page: page.page, pinned: !page.isPinned)
                            }
                        }
                    }
                    if !globalArtifacts.isEmpty {
                        Text("Global artifacts")
                            .font(.sans(Size.note, .semibold))
                            .foregroundStyle(look.quiet)
                            .accessibilityAddTraits(.isHeader)
                            .padding(.horizontal, 16)
                            .padding(.top, groups.isEmpty ? 4 : 14)
                            .padding(.bottom, 4)
                        ForEach(globalArtifacts) { item in
                            Button {
                                choose(.artifact(item.id, item.name))
                            } label: {
                                HStack(spacing: 10) {
                                    Icon(name: item.icon, size: Size.markColumn)
                                        .foregroundStyle(look.quiet)
                                        .frame(width: Size.projectTile, height: Size.projectTile)
                                    Text(item.name)
                                        .font(.threadTitle)
                                        .foregroundStyle(look.text)
                                        .lineLimit(1)
                                    Spacer(minLength: 8)
                                    Text(item.pinned == true ? "Pinned" : item.version.map { "v\($0)" } ?? "")
                                        .font(.note)
                                        .foregroundStyle(look.quiet)
                                }
                                .padding(.horizontal, 16)
                                .padding(.vertical, 10)
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                        }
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
    }
}

private struct PagesSheetRow: View {
    let page: SidebarPage
    let open: () -> Void
    let onTogglePin: () -> Void
    @Environment(\.look) private var look

    private var pinLabel: String {
        "\(page.isPinned ? "Unpin" : "Pin") \(page.name)"
    }

    var body: some View {
        HStack(spacing: 0) {
            Button(action: open) {
                HStack(spacing: 10) {
                    Icon(name: page.icon, size: Size.markColumn)
                        .foregroundStyle(look.quiet)
                        .frame(width: Size.markColumn, height: Size.markColumn)
                        .overlay(alignment: .topTrailing) {
                            if let unread = page.unread, !unread.isEmpty {
                                Circle()
                                    .fill(look.pageUnread(unread))
                                    .frame(width: 6, height: 6)
                                    .background { Circle().fill(look.pop).frame(width: 9, height: 9) }
                                    .offset(x: 2, y: -2)
                                    .allowsHitTesting(false)
                            }
                        }
                        .frame(width: Size.projectTile, height: Size.projectTile)
                    BesideOrBelow(spacing: 8, isApart: false) {
                        Text(page.name)
                            .font(.threadTitle)
                            .foregroundStyle(look.text)
                            .lineLimitIfUsual()
                    } second: {
                        if let by = page.by, !by.isEmpty {
                            Text(by)
                                .font(.besideTitle)
                                .foregroundStyle(look.quiet)
                                .lineLimitIfUsual()
                                .layoutPriority(1)
                        }
                    }
                    .multilineTextAlignment(.leading)
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
                .padding(.leading, 16)
                .padding(.trailing, 4)
                .holdsText(Size.row)
                .contentShape(Rectangle())
            }
            .buttonStyle(Press())
            .named(page.name)
            Button(action: onTogglePin) {
                Icon(name: page.isPinned ? "pinned" : "pin", size: Size.icon)
                    .foregroundStyle(page.isPinned ? look.text : look.quiet)
                    .frame(width: Size.row, height: Size.row)
                    .contentShape(Rectangle())
            }
            .buttonStyle(Press())
            .accessibilityLabel(pinLabel)
            .accessibilityAddTraits(page.isPinned ? .isSelected : [])
            .named(pinLabel)
            .padding(.trailing, 6)
        }
    }
}
