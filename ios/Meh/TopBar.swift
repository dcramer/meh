import SwiftUI

struct TopBarParent {
    let title: String
    let project: TopBarProject?
    let open: () -> Void
}

struct TopBarProject {
    let icon: String
    let tile: ProjectIconInfo?
    let name: String
}

struct TopBarItem {
    let icon: String
    let name: String
}

struct Bar<Content: View>: View {
    var back: (() -> Void)?
    var backToThreads = false
    @ViewBuilder let content: Content
    @Environment(\.showSidebar) private var showSidebar
    @Environment(\.column) private var column

    var body: some View {
        HStack(spacing: 0) {
            if let back {
                IconButton(icon: "chevron-left", name: "Back", action: back)
            } else if let showSidebar {
                switch showSidebar {
                case .sliding where backToThreads:
                    IconButton(icon: "chevron-left", name: "Threads", says: "Back to threads") { showSidebar() }
                case .sliding, .asColumn:
                    IconButton(icon: "panel-left", name: "Show the sidebar") { showSidebar() }
                }
            }
            content
        }
        .padding(.leading, back != nil || showSidebar != nil ? column.margin - IconButton.around : column.margin)
        .padding(.trailing, column.margin - IconButton.around)
        .onTopLine(height: Size.bar)
    }
}

struct TopBar<Trailing: View>: View {
    let title: String
    var titleIcon: ProjectIconInfo?
    var note: String?
    var noteIcon: String?
    var noteProjectIcon: ProjectIconInfo?
    var parent: TopBarParent?
    var profile: TopBarItem?
    var compactProfileIfTight = false
    var syncNote: SyncNote?
    var device: TopBarItem?
    var pr: PullRequests?
    var back: (() -> Void)?
    var backToThreads = false
    @ViewBuilder var trailing: Trailing
    @Environment(\.look) private var look
    @Environment(\.column) private var column
    @Environment(\.hasSideButtons) private var hasSideButtons
    @Environment(\.textScale) private var scale

    var body: some View {
        if hasSideButtons { oneLine } else { bar }
    }

    private var oneLine: some View {
        HStack(spacing: 0) {
            if let back {
                IconButton(icon: "chevron-left", name: "Back", action: back)
                    .padding(.leading, -IconButton.around)
            }
            if let titleIcon { ProjectIconView(icon: titleIcon).padding(.trailing, 10) }
            BesideOrBelow(alignment: .firstTextBaseline, spacing: 10, isApart: false) {
                Text(title)
                    .font(.barTitle)
                    .foregroundStyle(look.text)
                    .lineLimit(1)
                    .accessibilityAddTraits(.isHeader)
                    .named("Heading")
            } second: {
                Group {
                    if syncNote?.isUpdating == false {
                        if device != nil {
                            ViewThatFits(in: .horizontal) {
                                oneLineDetail(deviceName: device?.name, showsProfileName: true, showsNoteName: true)
                                oneLineDetail(deviceName: nil, showsProfileName: true, showsNoteName: true)
                            }
                        } else if compactsNoteForOfflineSync {
                            ViewThatFits(in: .horizontal) {
                                oneLineDetail(deviceName: nil, showsProfileName: true, showsNoteName: true)
                                oneLineDetail(deviceName: nil, showsProfileName: true, showsNoteName: false)
                            }
                        } else {
                            oneLineDetail(deviceName: nil, showsProfileName: true, showsNoteName: true)
                        }
                    } else if compactProfileIfTight, profile != nil, syncNote == nil, !isElsewhere {
                        ViewThatFits(in: .horizontal) {
                            oneLineDetail(deviceName: device?.name, showsProfileName: true, showsNoteName: true)
                            oneLineDetail(deviceName: device?.name, showsProfileName: false, showsNoteName: true)
                        }
                    } else {
                        oneLineDetail(deviceName: device?.name, showsProfileName: true, showsNoteName: true)
                    }
                }
                .font(.besideTitle)
                .foregroundStyle(look.quiet)
            }
            Spacer(minLength: 0)
            trailing
        }
        .padding(.horizontal, column.margin)
        .onTopLine(height: Size.row)
    }

    private var bar: some View {
        Bar(back: back, backToThreads: backToThreads) {
            if let parent {
                Button(action: parent.open) {
                    words.holdsText(Size.bar).contentShape(Rectangle())
                }
                .buttonStyle(Press())
                .accessibilityLabel(
                    [title, "in \(parent.title)", parent.project.map { "project \($0.name)" }, syncNote?.words ?? profile?.name, pr?.says].compactMap(\.self).joined(separator: ", "))
                .accessibilityHint("Opens \(parent.title)")
                .named("Back to \(parent.title)")
            } else {
                words
                    .accessibilityElement(children: .combine)
                    .accessibilityAddTraits(.isHeader)
            }
            Spacer(minLength: 0)
            trailing
        }
    }

    private var isElsewhere: Bool { parent?.project != nil }

    private var compactsNoteForOfflineSync: Bool {
        parent == nil && device == nil && compactProfileIfTight && note != nil && noteIcon != nil && noteProjectIcon == nil
    }

    private func oneLineDetail(deviceName: String?, showsProfileName: Bool, showsNoteName: Bool) -> some View {
        InALine(spacing: 10) {
            if let parent {
                Button(action: parent.open) {
                    Within(title: parent.title)
                        .frame(minHeight: Size.row)
                        .contentShape(Rectangle())
                }
                .buttonStyle(Press())
                .frame(height: scale.holds(Size.besideTitle))
                .accessibilityLabel("In \(parent.title)")
                .accessibilityHint("Opens \(parent.title)")
                .named("Back to \(parent.title)")
                if let project = parent.project {
                    BesideProject(tile: project.tile, icon: project.icon, name: project.name)
                }
            } else if let note {
                if let noteProjectIcon {
                    HStack(spacing: 5) {
                        ProjectIconView(icon: noteProjectIcon, size: 14)
                        Text(note).lineLimit(1)
                    }
                } else if let noteIcon {
                    BesideItem(icon: noteIcon, name: showsNoteName ? note : nil, spokenName: note)
                } else {
                    Text(note).lineLimit(1)
                }
            }
            profileOrSyncNote(showsProfileName: showsProfileName).fixedSize()
            if let device {
                BesideItem(icon: device.icon, name: isElsewhere ? nil : deviceName, spokenName: device.name).fixedSize()
            }
        }
    }

    private var words: some View {
        HStack(spacing: 10) {
            if let titleIcon { ProjectIconView(icon: titleIcon) }
            titleAndNote
        }
    }

    private var titleAndNote: some View {
        VStack(alignment: .leading, spacing: 1) {
            Text(title)
                .font(.barTitle)
                .foregroundStyle(look.text)
                .lineLimit(1)
            if note != nil || parent != nil || profile != nil || device != nil || syncNote != nil {
                Group {
                    if syncNote?.isUpdating == false {
                        if device != nil {
                            ViewThatFits(in: .horizontal) {
                                noteLine(deviceName: device?.name, showsProfileName: true, showsNoteName: true)
                                noteLine(deviceName: nil, showsProfileName: true, showsNoteName: true)
                            }
                        } else if compactsNoteForOfflineSync {
                            ViewThatFits(in: .horizontal) {
                                noteLine(deviceName: nil, showsProfileName: true, showsNoteName: true)
                                noteLine(deviceName: nil, showsProfileName: true, showsNoteName: false)
                            }
                        } else {
                            noteLine(deviceName: nil, showsProfileName: true, showsNoteName: true)
                        }
                    } else if compactProfileIfTight, profile != nil, syncNote == nil, !isElsewhere {
                        ViewThatFits(in: .horizontal) {
                            noteLine(deviceName: device?.name, showsProfileName: true, showsNoteName: true)
                            noteLine(deviceName: device?.name, showsProfileName: false, showsNoteName: true)
                        }
                    } else {
                        noteLine(deviceName: device?.name, showsProfileName: true, showsNoteName: true)
                    }
                }
                .font(.besideTitle)
                .foregroundStyle(look.quiet)
            }
        }
    }

    private func noteLine(deviceName: String?, showsProfileName: Bool, showsNoteName: Bool) -> some View {
        InALine(spacing: 10) {
            if let parent {
                Within(title: parent.title)
                if let project = parent.project {
                    BesideProject(tile: project.tile, icon: project.icon, name: project.name)
                }
            } else if let note {
                if let noteProjectIcon {
                    HStack(spacing: 5) {
                        ProjectIconView(icon: noteProjectIcon, size: 14)
                        Text(note).lineLimit(1)
                    }
                } else if let noteIcon {
                    BesideItem(icon: noteIcon, name: showsNoteName ? note : nil, spokenName: note)
                } else {
                    Text(note).lineLimit(1)
                }
            }
            profileOrSyncNote(showsProfileName: showsProfileName)
            if let device {
                BesideItem(icon: device.icon, name: isElsewhere ? nil : deviceName, spokenName: device.name).layoutPriority(1)
            }
            if let pr { PullRequestNumber(pr: pr) }
        }
    }

    @ViewBuilder private func profileOrSyncNote(showsProfileName: Bool) -> some View {
        let profileItem = profile.map {
            BesideItem(icon: $0.icon, name: (!showsProfileName || isElsewhere) ? nil : $0.name, spokenName: $0.name)
        }
        if let syncNote {
            ZStack(alignment: .leading) {
                if syncNote.isUpdating { profileItem.hidden() }
                SyncNoteLabel(note: syncNote)
            }
        } else {
            profileItem
        }
    }
}

private struct BesideProject: View {
    let tile: ProjectIconInfo?
    let icon: String
    let name: String
    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 5) {
            if let tile {
                ProjectIconView(icon: tile, size: 14)
            } else {
                Icon(name: icon, size: 12).foregroundStyle(look.faint)
            }
            Text(name).lineLimit(1)
        }
    }
}

private struct BesideItem: View {
    let icon: String
    let name: String?
    var spokenName: String?
    @Environment(\.look) private var look

    var body: some View {
        let spoken = name ?? spokenName ?? ""
        HStack(spacing: 5) {
            Icon(name: icon, size: 12).foregroundStyle(look.faint)
            if let name { Text(name).lineLimit(1) }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(spoken)
        .accessibilityHidden(spoken.isEmpty)
    }
}

private struct PullRequestNumber: View {
    let pr: PullRequests

    var body: some View {
        HStack(spacing: 5) {
            PullRequestIcon(pr: pr)
            Text(pr.words).monospacedDigit()
        }
        .fixedSize()
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(pr.says)
    }
}
