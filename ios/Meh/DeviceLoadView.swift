import SwiftUI

struct DeviceLoad: Codable, Equatable, Sendable {
    struct Meter: Codable, Equatable, Identifiable, Sendable {
        let kind: String
        let name: String
        let value: String
        let percent: Int
        let note: String
        let isShort: Bool
        let needsYou: Bool
        var id: String { kind }
    }

    struct ThreadLine: Codable, Equatable, Identifiable, Sendable {
        let thread: String
        let title: String
        let about: String
        let says: String
        var id: String { thread }
    }

    struct DayPane: Codable, Equatable, Sendable {
        let title: String
        let hasData: Bool
        let threadsLabel: String?
        let othersLabel: String?
        let hasSplit: Bool
        let scale: [String]
        let times: [String]
        let steps: [[Double]?]
        let heading: String
        let none: String
        let threads: [ThreadLine]
    }

    struct DiskPart: Codable, Equatable, Identifiable, Sendable {
        let name: String
        let size: String
        let share: Double
        let holds: String
        var id: String { name }
    }

    struct DiskPane: Codable, Equatable, Sendable {
        let title: String
        let total: String
        let ofUsed: String
        let parts: [DiskPart]
        let heading: String
        let none: String
        let threads: [ThreadLine]
    }

    struct CleanedUp: Codable, Equatable, Sendable {
        let freed: String
        let threads: [ThreadLine]
    }

    let device: String
    let isNow: Bool
    let opensOn: String
    let beside: String?
    let isOld: Bool
    let whyNone: String?
    let meters: [Meter]
    let cpu: DayPane?
    let memory: DayPane?
    let disk: DiskPane?
    let cleaned: CleanedUp?
    let hasThreads: Bool

    var hasReport: Bool { cpu != nil || memory != nil || disk != nil }
}

struct DeviceLoadSection: View {
    let load: DeviceLoad
    let openThread: (String) -> Void
    @State private var chosen: String?
    @Environment(\.look) private var look

    private var selected: String { chosen ?? load.opensOn }

    private var selectedThreads: (heading: String, none: String, lines: [DeviceLoad.ThreadLine])? {
        guard load.hasThreads else { return nil }
        switch selected {
        case "cpu":
            guard let pane = load.cpu else { return nil }
            return (pane.heading, pane.none, pane.threads)
        case "disk":
            guard let pane = load.disk else { return nil }
            return (pane.heading, pane.none, pane.threads)
        default:
            guard let pane = load.memory else { return nil }
            return (pane.heading, pane.none, pane.threads)
        }
    }

    var body: some View {
        if !load.meters.isEmpty {
            VStack(alignment: .leading, spacing: 24) {
                VStack(alignment: .leading, spacing: 12) {
                    BesideOrBelow(alignment: .firstTextBaseline, spacing: 8, least: 8) {
                        Text("Load")
                            .font(.heading)
                            .foregroundStyle(look.text)
                            .accessibilityAddTraits(.isHeader)
                    } second: {
                        if let beside = load.beside {
                            Text(beside)
                                .font(.control)
                                .foregroundStyle(look.quiet)
                                .monospacedDigit()
                                .lineLimit(1)
                        }
                    }
                    VStack(alignment: .leading, spacing: 0) {
                        SideBySide(spacing: 4) {
                            ForEach(load.meters) { meter in
                                MeterSegment(
                                    meter: meter,
                                    isOld: load.isOld,
                                    isSelected: load.hasReport && selected == meter.kind,
                                    isInteractive: load.hasReport
                                ) {
                                    chosen = meter.kind
                                }
                            }
                        }
                        if load.hasReport {
                            pane
                                .padding(.horizontal, 10)
                                .padding(.top, 14)
                                .padding(.bottom, 8)
                        } else if let why = load.whyNone {
                            Text(why)
                                .font(.control)
                                .foregroundStyle(look.quiet)
                                .fixedSize(horizontal: false, vertical: true)
                                .padding(.horizontal, 10)
                                .padding(.top, 14)
                                .padding(.bottom, 8)
                        }
                    }
                    .padding(6)
                    .background(look.raise, in: RoundedRectangle(cornerRadius: Rounded.popup))
                }
                if let threads = selectedThreads {
                    VStack(alignment: .leading, spacing: 12) {
                        Text(threads.heading)
                            .font(.heading)
                            .foregroundStyle(look.text)
                            .accessibilityAddTraits(.isHeader)
                        VStack(spacing: 2) {
                            if threads.lines.isEmpty {
                                Panel {
                                    Text(threads.none)
                                        .font(.control)
                                        .foregroundStyle(look.quiet)
                                }
                            } else {
                                ForEach(threads.lines) { line in
                                    LoadThreadRow(line: line) { openThread(line.thread) }
                                }
                            }
                        }
                        .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
                    }
                }
            }
            .onChange(of: load.device) { chosen = nil }
        }
    }

    @ViewBuilder
    private var pane: some View {
        switch selected {
        case "cpu":
            if let cpu = load.cpu { DayPaneView(pane: cpu) }
        case "disk":
            if let disk = load.disk { DiskPaneView(pane: disk) }
        default:
            if let memory = load.memory { DayPaneView(pane: memory) }
        }
    }
}

struct DeviceCleanedSection: View {
    let cleaned: DeviceLoad.CleanedUp
    let openThread: (String) -> Void
    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            BesideOrBelow(alignment: .firstTextBaseline, spacing: 8, least: 8) {
                Text("Cleaned up")
                    .font(.heading)
                    .foregroundStyle(look.text)
                    .accessibilityAddTraits(.isHeader)
            } second: {
                Text(cleaned.freed)
                    .font(.control)
                    .foregroundStyle(look.quiet)
                    .lineLimit(1)
            }
            VStack(spacing: 2) {
                ForEach(cleaned.threads) { line in
                    LoadThreadRow(line: line) { openThread(line.thread) }
                }
            }
            .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
        }
    }
}

private struct MeterSegment: View {
    let meter: DeviceLoad.Meter
    let isOld: Bool
    let isSelected: Bool
    let isInteractive: Bool
    let action: () -> Void
    @Environment(\.look) private var look

    private var segmentGround: Color {
        guard isSelected else { return .clear }
        return look.isDark ? look.raise3 : look.ink
    }

    private var trackColour: Color {
        isSelected == look.isDark ? look.bar : look.raise3
    }

    private var fillColour: Color {
        meter.isShort ? look.text : look.quiet
    }

    var body: some View {
        Button(action: action) {
            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 4) {
                    Text(meter.name)
                        .font(.note)
                        .foregroundStyle(isSelected ? look.text : look.quiet)
                        .lineLimit(1)
                    if meter.needsYou {
                        StateMark(state: .needsYou)
                    }
                    Spacer(minLength: 2)
                }
                Text(meter.value.isEmpty ? "—" : meter.value)
                    .font(.sans(Size.control, .semibold))
                    .monospacedDigit()
                    .foregroundStyle(isOld ? look.quiet : look.text)
                    .lineLimit(1)
                    .minimumScaleFactor(0.8)
                GeometryReader { space in
                    let share = min(max(Double(meter.percent) / 100.0, 0), 1)
                    Capsule()
                        .fill(trackColour)
                        .overlay(alignment: .leading) {
                            if share > 0 {
                                Capsule()
                                    .fill(fillColour)
                                    .frame(width: max(4, space.size.width * share))
                            }
                        }
                }
                .frame(height: 5)
                .opacity(isOld ? 0.6 : 1)
                .animation(Motion.usual, value: meter.percent)
                Text(meter.note.isEmpty ? " " : meter.note)
                    .font(.note)
                    .foregroundStyle(look.quiet)
                    .lineLimit(1)
                    .minimumScaleFactor(0.82)
            }
            .padding(.horizontal, 8)
            .padding(.vertical, 8)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(segmentGround, in: RoundedRectangle(cornerRadius: Rounded.control))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(!isInteractive)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(isSelected ? .isSelected : [])
        .named(meter.name)
    }
}

private struct DayPaneView: View {
    let pane: DeviceLoad.DayPane
    @Environment(\.textScale) private var scale
    @Environment(\.look) private var look

    private static let chartHeight: CGFloat = 104

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            BesideOrBelow(alignment: .firstTextBaseline, spacing: 8, least: 4) {
                Text(pane.title)
                    .font(.note)
                    .foregroundStyle(look.quiet)
                    .lineLimitIfUsual()
            } second: {
                if pane.hasSplit {
                    InALine(spacing: 10) {
                        legendItem(colour: look.quiet, name: "Threads", value: pane.threadsLabel)
                        legendItem(colour: look.bar, name: "Other", value: pane.othersLabel)
                    }
                }
            }
            if !pane.hasData {
                Text("Not measured yet")
                    .font(.control)
                    .foregroundStyle(look.quiet)
                    .frame(maxWidth: .infinity, minHeight: Self.chartHeight + 22, alignment: .topLeading)
            } else {
                HStack(alignment: .top, spacing: 8) {
                    VStack(alignment: .trailing, spacing: 0) {
                        Text(pane.scale.first ?? "")
                        Spacer(minLength: 0)
                        Text(pane.scale.count > 1 ? pane.scale[1] : "")
                        Spacer(minLength: 0)
                        Text(pane.scale.last ?? "0")
                    }
                    .font(.note)
                    .monospacedDigit()
                    .foregroundStyle(look.quiet)
                    .frame(width: scale.holds(40), height: Self.chartHeight, alignment: .trailing)

                    VStack(spacing: 6) {
                        Canvas { context, size in
                            let guideY: [CGFloat] = [0.5, (size.height / 2).rounded() + 0.5, size.height - 0.5]
                            for y in guideY {
                                let rect = CGRect(x: 0, y: y, width: size.width, height: 1)
                                context.fill(Path(rect), with: .color(look.line))
                            }
                            let count = max(pane.steps.count, 1)
                            let slot = size.width / CGFloat(count)
                            let barWidth = max(1, slot - 1)
                            for (index, pair) in pane.steps.enumerated() {
                                guard let pair, pair.count == 2 else { continue }
                                let threadsH = (CGFloat(pair[0]) * size.height).rounded()
                                let othersH = (CGFloat(pair[1]) * size.height).rounded()
                                let x = CGFloat(index) * slot
                                var bottom = size.height
                                if threadsH >= 1 {
                                    let rect = CGRect(x: x, y: max(0, bottom - threadsH), width: barWidth, height: min(threadsH, bottom))
                                    context.fill(Path(rect), with: .color(look.quiet))
                                    bottom -= threadsH + 1
                                }
                                if othersH >= 1, bottom > 0 {
                                    let height = min(othersH, bottom)
                                    let rect = CGRect(x: x, y: max(0, bottom - height), width: barWidth, height: height)
                                    context.fill(Path(rect), with: .color(look.bar))
                                }
                            }
                        }
                        .frame(height: Self.chartHeight)

                        HStack(spacing: 0) {
                            ForEach(Array(pane.times.enumerated()), id: \.offset) { offset, time in
                                Text(time)
                                    .font(.note)
                                    .monospacedDigit()
                                    .foregroundStyle(look.quiet)
                                if offset < pane.times.count - 1 {
                                    Spacer(minLength: 0)
                                }
                            }
                            Spacer(minLength: 0)
                            Text("Now")
                                .font(.note)
                                .foregroundStyle(look.quiet)
                        }
                    }
                }
            }
        }
    }

    private func legendItem(colour: Color, name: String, value: String?) -> some View {
        HStack(spacing: 4) {
            RoundedRectangle(cornerRadius: 2)
                .fill(colour)
                .frame(width: 8, height: 8)
            Text(name)
                .font(.note)
                .foregroundStyle(look.text)
                .lineLimit(1)
            if let value, !value.isEmpty {
                Text(value)
                    .font(.note)
                    .monospacedDigit()
                    .foregroundStyle(look.quiet)
                    .lineLimit(1)
            }
        }
    }
}

private struct DiskPaneView: View {
    let pane: DeviceLoad.DiskPane
    @Environment(\.textScale) private var scale
    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            BesideOrBelow(alignment: .firstTextBaseline, spacing: 6, least: 4) {
                Text(pane.title)
                    .font(.note)
                    .foregroundStyle(look.quiet)
            } second: {
                HStack(spacing: 4) {
                    Text(pane.total)
                        .font(.sans(Size.note, .semibold))
                        .monospacedDigit()
                        .foregroundStyle(look.text)
                    Text(pane.ofUsed)
                        .font(.note)
                        .monospacedDigit()
                        .foregroundStyle(look.quiet)
                }
            }
            if pane.parts.isEmpty {
                Text("Not measured yet")
                    .font(.control)
                    .foregroundStyle(look.quiet)
                    .frame(maxWidth: .infinity, minHeight: 126, alignment: .topLeading)
            } else {
                VStack(spacing: 6) {
                    ForEach(pane.parts) { part in
                        Group {
                            if scale.isLarge {
                                VStack(alignment: .leading, spacing: 0) {
                                    BesideOrBelow(spacing: 10) { name(of: part) } second: { size(of: part) }
                                    bar(of: part)
                                }
                            } else {
                                HStack(spacing: 10) {
                                    name(of: part).lineLimit(1).frame(width: 92, alignment: .leading)
                                    bar(of: part)
                                    size(of: part).lineLimit(1).frame(width: 56, alignment: .trailing)
                                }
                            }
                        }
                        .accessibilityElement(children: .combine)
                        .accessibilityLabel("\(part.name), \(part.size)")
                    }
                }
                .frame(minHeight: 126, alignment: .top)
            }
        }
    }

    private func name(of part: DeviceLoad.DiskPart) -> some View {
        Text(part.name).font(.note).foregroundStyle(look.text)
    }

    private func size(of part: DeviceLoad.DiskPart) -> some View {
        Text(part.size).font(.note).monospacedDigit().foregroundStyle(look.quiet)
    }

    private func bar(of part: DeviceLoad.DiskPart) -> some View {
        GeometryReader { space in
            let width = max(3, space.size.width * part.share)
            RoundedRectangle(cornerRadius: 2)
                .fill(look.quiet)
                .frame(width: width, height: 8)
                .frame(maxHeight: .infinity, alignment: .center)
        }
        .frame(height: 16)
    }
}

private struct LoadThreadRow: View {
    let line: DeviceLoad.ThreadLine
    let open: () -> Void
    @Environment(\.look) private var look

    var body: some View {
        Button(action: open) {
            Panel {
                HStack(spacing: 12) {
                    BesideOrBelow(spacing: 12, least: 8) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(line.title)
                                .font(.sans(Size.control, .medium))
                                .foregroundStyle(look.text)
                                .lineLimitIfUsual()
                            Text(line.about)
                                .font(.note)
                                .foregroundStyle(look.quiet)
                                .lineLimitIfUsual()
                        }
                        .multilineTextAlignment(.leading)
                    } second: {
                        Text(line.says)
                            .font(.control)
                            .monospacedDigit()
                            .foregroundStyle(look.quiet)
                            .lineLimit(1)
                    }
                    Icon(name: "chevron-right", size: 14)
                        .foregroundStyle(look.quiet)
                }
            }
        }
        .buttonStyle(Press())
        .accessibilityElement(children: .combine)
        .named(line.title)
    }
}
