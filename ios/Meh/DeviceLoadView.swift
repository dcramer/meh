import SwiftUI

extension LoadMeter: Identifiable {
    var id: LoadKind { kind }
}

extension LoadThread: Identifiable {
    var id: String { thread }
}

extension DiskPart: Identifiable {
    var id: String { name }
}

struct DeviceLoadSection: View {
    let load: DeviceLoad
    let openThread: (String) -> Void
    @State private var chosen: LoadKind?
    @Environment(\.look) private var look

    private var selected: LoadKind { chosen ?? load.opensOn }

    private var selectedThreads: LoadThreads? {
        guard let report = load.report, report.hasThreads else { return nil }
        switch selected {
        case .cpu: return report.cpu.threads
        case .memory: return report.memory.threads
        case .disk: return report.disk.threads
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
                                    isSelected: load.report != nil && selected == meter.kind,
                                    isInteractive: load.report != nil
                                ) {
                                    chosen = meter.kind
                                }
                            }
                        }
                        .fixedSize(horizontal: false, vertical: true)
                        if let report = load.report {
                            pane(of: report)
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
                    .outlined(RoundedRectangle(cornerRadius: Rounded.popup))
                }
                if let threads = selectedThreads {
                    VStack(alignment: .leading, spacing: 12) {
                        Text(threads.heading)
                            .font(.heading)
                            .foregroundStyle(look.text)
                            .accessibilityAddTraits(.isHeader)
                        VStack(spacing: 1) {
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
                        .outlinedGroup()
                    }
                }
            }
            .onChange(of: load.device) { chosen = nil }
        }
    }

    @ViewBuilder
    private func pane(of report: LoadDetails) -> some View {
        switch selected {
        case .cpu: DayPaneView(pane: report.cpu)
        case .memory: DayPaneView(pane: report.memory)
        case .disk: DiskPaneView(pane: report.disk)
        }
    }
}

struct DeviceCleanedSection: View {
    let cleaned: CleanedUp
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
            VStack(spacing: 1) {
                ForEach(cleaned.threads) { line in
                    LoadThreadRow(line: line) { openThread(line.thread) }
                }
            }
            .outlinedGroup()
        }
    }
}

private struct MeterSegment: View {
    let meter: LoadMeter
    let isOld: Bool
    let isSelected: Bool
    let isInteractive: Bool
    let action: () -> Void
    @Environment(\.look) private var look

    private var segmentGround: Color { isSelected ? look.pick : .clear }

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
                HatchMeter(percent: Double(meter.percent), colour: fillColour, minimum: 4)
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
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .background(segmentGround, in: RoundedRectangle(cornerRadius: Rounded.control))
            .contentShape(Rectangle())
        }
        .buttonStyle(Press(whenOff: 0.5))
        .disabled(!isInteractive)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(isSelected ? .isSelected : [])
        .named(meter.name)
    }
}

private struct DayPaneView: View {
    let pane: LoadDay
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
                if let split = pane.split {
                    InALine(spacing: 10) {
                        legendItem(colour: look.quiet, name: "Threads", value: split.threads)
                        legendItem(colour: look.ring, name: "Other", value: split.others)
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
                        Text(pane.scale.top)
                        Spacer(minLength: 0)
                        Text(pane.scale.middle)
                        Spacer(minLength: 0)
                        Text(pane.scale.bottom)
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
                            for (index, step) in pane.steps.enumerated() {
                                guard let step else { continue }
                                let threadsH = (CGFloat(step.threads) * size.height).rounded()
                                let othersH = (CGFloat(step.others) * size.height).rounded()
                                let x = CGFloat(index) * slot
                                var bottom = size.height
                                if threadsH >= 1 {
                                    let rect = CGRect(x: x, y: max(0, bottom - threadsH), width: barWidth, height: min(threadsH, bottom))
                                    context.hatchBar(in: rect, colour: look.quiet, vertical: true)
                                    bottom -= threadsH + 1
                                }
                                if othersH >= 1, bottom > 0 {
                                    let height = min(othersH, bottom)
                                    let rect = CGRect(x: x, y: max(0, bottom - height), width: barWidth, height: height)
                                    context.hatchBar(in: rect, colour: look.ring, vertical: true)
                                }
                            }
                        }
                        .frame(height: Self.chartHeight)

                        HStack(spacing: 0) {
                            ForEach(Array(pane.times.enumerated()), id: \.offset) { _, time in
                                Text(time)
                                    .font(.note)
                                    .monospacedDigit()
                                    .foregroundStyle(look.quiet)
                                Spacer(minLength: 0)
                            }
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
    let pane: LoadDisk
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

    private func name(of part: DiskPart) -> some View {
        Text(part.name).font(.note).foregroundStyle(look.text)
    }

    private func size(of part: DiskPart) -> some View {
        Text(part.size).font(.note).monospacedDigit().foregroundStyle(look.quiet)
    }

    private func bar(of part: DiskPart) -> some View {
        GeometryReader { space in
            let width = max(3, space.size.width * part.share)
            HatchBar(colour: look.quiet)
                .frame(width: width, height: 8)
                .frame(maxHeight: .infinity, alignment: .center)
        }
        .frame(height: 16)
    }
}

private struct LoadThreadRow: View {
    let line: LoadThread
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
