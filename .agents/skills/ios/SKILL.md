---
name: ios
description: Builds, screenshots and verifies changes to the meh iPhone and iPad app on a Mac without overtesting. Use whenever editing ios/ or crates/meh-phone/, building or running the iOS app, taking iOS screenshots, checking a screen or layout, or running or writing iOS UI tests. Not for the desktop app (use look) or TestFlight releases without asking.
---

# Work on the iPhone app

Use `./dev ios`, never `xcodebuild`. It owns the shared compilation cache, Apple Development signing, disk pruning, and the build and run slots that agents on one Mac share. `./dev ios` alone lists every command.

Match the check to what changed. Start with the fastest layer that proves the change, read the screenshots you take, and **never run the full `./dev ios uitest` suite or `./dev ios qa` for a targeted change**.

## Pick the right check

| What changed | Verify with | Skip |
| --- | --- | --- |
| Rust state, protocol, drafts, view models (`crates/meh-phone`) | `cargo nextest run --locked -p meh-phone` (filter with `-E 'package(meh-phone) & test(...)'` while iterating) | Simulator, `uitest`, `qa` |
| SwiftUI layout, copy, styling, icons, themes (`ios/Meh`) | `./dev ios build`, `./dev ios look start` + `./dev ios shot <screen> dark` and `light` (plus `--size 890x626` if wide/iPad layout adapts), read the PNGs, then `./dev ios build --phone` | Full `uitest`, `qa` |
| Platform bridge, `#if targetEnvironment(macCatalyst)` / `#if os(iOS)`, `ios/Platform`, `ios/project.yml`, FFI imports | `./dev ios build` and `./dev ios build --phone`, plus only the affected screen or test | Full `uitest`, `qa` |
| One interactive feature (composer, skills, notifications, menus, pairing, WebKit frame, sidebar gestures) | `./dev ios uitest <Suite>/<testMethod>` (or `<Suite>`), read `target/ios-uitest/shots`, plus `./dev ios build` | Other suites, unfiltered `uitest`, `qa` |
| iPad rotation or iPhone Duo fold/crease layout | `./dev ios uitest --on ipad LayoutTests/testAnIPadKeepsColumnsAndTheChoiceWhenItTurns` or `--on duo LayoutTests/testFoldingADuoKeepsYourPlaceAndWhatYouTyped` | Full `uitest` on all devices |
| Accessibility labels, contrast, hit targets, or a new screen | `./dev ios shot` in `light` and `dark`, then `./dev ios uitest AuditTests` | Unrelated feature suites |
| Cross-cutting shell, navigation, theming, pairing, or `ios/Meh/Gateway.swift` connection lifecycle | `./dev ios qa` (read `target/ios-qa/shots`), plus any affected `uitest` suite | Unfiltered `uitest` unless every area changed |
| `web/conversation` shown inside iOS | `web/conversation` checks first, then `./dev ios shot thread dark` and `light` (and `FrameTests` only if `ios/Meh/PageView.swift` or frame interaction changed) | Full `uitest`, `qa` |

## Fast loop on the Mac build

Every platform difference lives in `ios/Platform`, so the Mac Catalyst build tells the truth about `ios/Meh` in seconds instead of minutes.

```sh
./dev ios build
./dev ios look start
./dev ios shot thread dark
./dev ios shot thread light
./dev ios shot thread dark --size 890x626 --name thread-wide
./dev ios look stop
```

- Screens: `pair`, `lock`, `locked`, `sidebar`, `jump`, `thread`, `live`, `new`, `usage`, `settings`, `profile`, `devices`, `notifications`. All but `pair` need `./dev ios look start` first. `live` needs `--browser` there, and `--thread Explain --say browser` once.
- Options: `--thread <words>`, `--typed <words>`, `--say <words>`, `--size <WxH>`, `--name <file>`.
- Pictures land in `target/ios-shots/<name>.png`. **Read the pictures.** A passing build or test doesn't catch clipped labels, contrast bugs, or broken spacing.
- `./dev ios look` uses the same pretend prompts as desktop (`quick`, `long`, `fail`, `wide`, `escape`, `connector`, etc.) — see [pretend.md](../look/pretend.md).
- Before finishing any Swift, `ios/project.yml`, or FFI change, run `./dev ios build --phone` once. Mac Catalyst misses `#if !targetEnvironment(macCatalyst)` code and iOS-only imports.

## Targeted UI tests

Boot a simulator only for behavior Mac Catalyst can't verify: the software keyboard, paste/attach, safe areas, edge swipes, scroll/fling physics, notifications, deep links, WebKit framing, rotation/folding, or Apple's accessibility audit.

Pass the exact class or method (you can pass several in one run so the gateway and simulator boot once):

```sh
./dev ios uitest ThreadTests/testAModelIsPickedForANewThreadAndForOneThatRuns
./dev ios uitest ComposerTests
./dev ios uitest LayoutTests/testTheSidebarComesAndGoes AuditTests
./dev ios uitest --on ipad LayoutTests/testAnIPadKeepsColumnsAndTheChoiceWhenItTurns
```

Pick from what each suite in `ios/UITests` actually covers:

| Suite | Covers |
| --- | --- |
| `AuditTests` | Apple's accessibility audit across pair, sidebar, thread, live screen, new thread and settings (light + dark) |
| `ComposerTests` | Keyboard dismiss on scroll, photo attach, paste image/text (touch and keys), draft survival across kill |
| `FrameTests` | Embedded page/connector app frame, tool calls, external link prompt, wide scroll, sandbox escape (`scripts/look/escape.mjs`) |
| `LayoutTests` | Sidebar drawer/columns, edge swipe, keyboard vs column, Jump search, iPad rotation (`--on ipad`), Duo crease, fold & side buttons (`--on duo`) |
| `NotificationTests` | Tap notification to open thread, clear once answered, answer from notification action, row swipe/context actions |
| `PairingTests` | `meh://pair/` camera/deep-link pairing |
| `SkillsTests` | Skill picker in both composers and looks, dismissal, long-message scroll, device switch, keyboard selection |
| `ThreadTests` | Device picker, model/effort picker on new & running thread, rename/pin/archive menus, archive confirmation when running |

- Read the screenshots in `target/ios-uitest/shots` after a run: assertions can pass while the layout is wrong.
- Only run unfiltered `./dev ios uitest` when you changed shared test harness code (`ios/UITests/Phone.swift`) or cross-cutting app/WebKit wiring that affects every suite — and say why.
- On macOS 27, `./dev ios uitest` needs Xcode 27.

## Writing new verification

- **Logic, state, formatting, or view models:** add a Rust unit test in `crates/meh-phone`.
- **Visual layout or a new screen:** check it with `./dev ios shot` (add a `Screen` case in `ios/Meh/Shot.swift` if needed).
- **Interactive iOS-only behavior or regression:** add a focused test method to the matching suite in `ios/UITests`, and run only that method.

## Interactive runs and cleanup

- `./dev ios run` opens the Mac Catalyst build in the background; quit it when done — it holds a run slot.
- `./dev ios sim [--on iphone|ipad|duo]` installs and launches in this checkout's own simulator (auto-pairing with `./dev ios look start` if running). Run `./dev ios sim stop` when done: at most two `meh` simulators may run at once across all checkouts on a Mac.
- `./dev ios device` installs onto a connected, unlocked, trusted iPhone — only when asked.
- Never run `./dev ios testflight` without asking.

## Before calling an iOS change done

1. `./dev ios build` passes with zero warnings, and `./dev ios build --phone` passes if Swift, `ios/project.yml`, or FFI changed.
2. Relevant Rust tests (`crates/meh-phone`) pass.
3. Affected screens were visually read in both `dark` and `light` (plus wide `--size` if layout adapts, and any empty/error state the change can hit).
4. Only the matching UI test(s) (or `./dev ios qa` for cross-cutting changes) ran and passed, and their screenshots were inspected.
5. Shared resources are released: `./dev ios look stop`, `./dev ios sim stop`, and any `./dev ios run` window quit.
6. Say what you verified (which shots and tests) and what you didn't (for example, real device, iPad, or Duo).

## Traps and debugging

When something fails, read the log before guessing or retrying: `target/ios.noindex/build.log`, `target/ios.noindex/phone.log`, `target/ios-uitest/test.log`, `target/ios-uitest/result.xcresult`, or `target/ios-qa/seen.json`.

- **Nothing may wait for a click.** Sign with the Apple Development certificate, never ad hoc, or macOS prompts again.
- **Controls are found by `.named(…)`.** Anything hidden visually must be hidden from accessibility too.
- **On Mac Catalyst, XCUITest taps report success and reach nothing.** Always run XCUITest on a simulator.
- **`typeText` types arrows as letters.** Use `typeKey`, and `typeKey("\n")` for Enter.
- **On the Duo, no plain key arrives,** its screenshots lie on their side, and `simctl io screenshot` needs `--display`.
- **Apple's speech engine and Metal aren't in the simulator.** Pass `-MehHears <recording.wav>` in a debug build to stand in for a microphone.
- **Wait for an element,** never for `simctl launch` to return.
