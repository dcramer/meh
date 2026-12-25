import OSLog

enum Timings {
    private static let log = Logger(subsystem: "tools.meh.phone", category: "speech")

    static func loaded(_ engine: Speech.Engine, in took: Duration) {
        log.notice("\(engine.rawValue, privacy: .public) loaded in \(ms(took), privacy: .public) ms")
    }

    static func wrote(_ engine: Speech.Engine, in took: Duration, of recording: Duration) {
        log.notice(
            "\(engine.rawValue, privacy: .public) wrote \(ms(recording), privacy: .public) ms of speech, \(ms(took), privacy: .public) ms after stopping"
        )
    }

    static func failed(_ engine: Speech.Engine, _ error: any Error) {
        log.error(
            "\(engine.rawValue, privacy: .public) couldn't be loaded: \(error.localizedDescription, privacy: .public)")
    }

    static func startsOver(_ engine: Speech.Engine, because why: String) {
        log.error("\(engine.rawValue, privacy: .public) starts over: \(why, privacy: .public)")
    }

    private static func ms(_ time: Duration) -> Int { Int(time / .milliseconds(1)) }
}
