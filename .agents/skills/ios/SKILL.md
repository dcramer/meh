---
name: ios
description: Build, screenshot and verify changes to the meh iPhone and iPad app on a Mac, with the smallest check that proves them. Use when editing ios/ or crates/meh-phone/, building or running the iOS app, taking iOS screenshots, or running or writing iOS UI tests. Not for the desktop app (look).
---

# Work on the iPhone app

Use `mise ios`, never `xcodebuild`: it signs, and shares the cache and the build slots that agents on one Mac have. Alone, it lists
every command, screen and option.

**Run the smallest check that proves the change.** All of `mise ios uitest` or `mise ios qa` for a change to one screen wastes the
Mac that others share.

| What changed | Verify with |
| --- | --- |
| Rust in `crates/meh-phone` | `mise x -- cargo nextest run --locked --workspace -E 'package(meh-phone)'` |
| How a screen looks or reads | `mise ios shot` in `dark` and `light`, and wide with `--size 890x626` if the layout adapts |
| `ios/Platform`, `ios/project.yml`, `#if`, or what's imported from Rust | `mise ios build` and `mise ios build --phone`, and the screen it affects |
| How one feature behaves | Its test: `mise ios uitest ThreadTests/testAThreadIsRenamedPinnedAndArchived` |
| Turning an iPad, folding a Duo | That test in `LayoutTests`, with `--on ipad` or `--on duo` |
| A new screen, labels, contrast, or how big something to tap is | `mise ios shot`, then `mise ios uitest AuditTests` |
| Navigation, theming, pairing, or the connection in `Gateway.swift` | `mise ios qa`, and the tests it affects |
| `web/conversation` | Its own checks, then `mise ios shot thread` in `dark` and `light`. `FrameTests` only if `PageView.swift` or how a frame is used changed |
| `ios/UITests/Phone.swift`, or something every suite goes through | All of `mise ios uitest`. Say why |

After any change to Swift, `project.yml` or what's imported from Rust, run `mise ios build --phone` once: the Mac build misses code and
imports that only iOS has.

## Take pictures

```sh
mise ios look start
mise ios shot thread dark
mise ios shot thread light --size 890x626 --name thread-wide
mise ios look stop
```

This uses the Mac build, which takes seconds. **Read the pictures,** in `target/ios-shots`: a passing build or test doesn't see clipped
words or bad contrast. Also take the empty and failed states your change can hit, with `--mock` or `--say`.
[pretend.md](../look/pretend.md) says which words lead to which state. `live` needs `--browser` at the start, and
`--thread Explain --say browser` once.

## Test in a simulator

Only for what the Mac build can't show: the software keyboard, pasting, safe areas, swipes, notifications, links into the app, pages,
turning and folding. The names of the tests in `ios/UITests` say what each covers. Name several in one run, so everything starts once.
Then read `target/ios-uitest/shots`: a test can pass on a broken layout.

A new test goes in `crates/meh-phone` if it's about logic, state or words. Only what's interactive and just on iOS gets a method in
`ios/UITests`.

## Before you call it done

- Free what others wait for: `mise ios look stop`, `mise ios sim stop`, and quit the window of `mise ios run`. Only two simulators
  may run on a Mac.
- Say what you verified and what you didn't, such as a real phone, an iPad or a Duo.
- `mise ios device` and TestFlight only when asked. The skill `release` says who a TestFlight build is for.

## When it fails

Read the log it names before you try again.

- **Controls are found by `.named(…)`.** What's hidden from sight has to be hidden from accessibility too.
- **On the Mac build, XCUITest's taps report success and reach nothing.** Use a simulator.
- **`typeText` types arrows as letters.** Use `typeKey`, and `typeKey("\n")` for Enter.
- **On the Duo, no plain key arrives,** its screenshots lie on their side, and `simctl io screenshot` needs `--display`.
- **Apple's speech engine and Metal aren't in the simulator.** `-MehHears <recording.wav>` in a debug build stands in for a microphone.
- **Wait for an element,** never for `simctl launch` to return.
- **On macOS 27,** `mise ios uitest` needs Xcode 27.
