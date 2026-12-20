# ios

## Intent

Have an agent build, visually inspect, and verify changes to the meh iPhone and iPad app on a Mac using the smallest check that proves the change — without running the entire UI test suite on every edit.

## Scope

- In: choosing the right verification layer (`meh-phone` unit tests, Mac Catalyst `build` and `shot`, `build --phone`, targeted `uitest`, `qa`, interactive `run`/`sim`), reading screenshots, adding targeted verification, cleaning up shared Mac slots/simulators, and iOS test traps.
- Out: iOS product architecture, intentional differences from desktop, runtime platform quirks and WebKit security (`docs/ios.md`), desktop app QA (`look`), TestFlight releasing (`docs/releasing.md`), and shared design rules (`DESIGN.md`).

## Triggers

- Should: editing `ios/` or `crates/meh-phone/`, "verify this on iOS", "take a screenshot of the iPhone app", "run the iOS UI tests", "check this on iPad/Duo", fixing an iOS build or simulator test failure.
- Should not: desktop app UI checks (`look`), backend-only `mehd` changes that don't affect `meh-phone` or `ios/`, TestFlight releases unless asked.

## Runtime contract

`SKILL.md` is all an agent reads, plus `.agents/skills/look/pretend.md` when it needs a pretend-agent prompt. The program is `scripts/ios.sh`, run by `./dev ios`; its own usage text is the reference for flags, so `SKILL.md` focuses on choosing and combining checks.

## Evidence

- Agents working on a single iOS feature routinely ran unfiltered `./dev ios uitest` (all 8 suites, 30+ tests) or `./dev ios qa` when a targeted `uitest <Suite>/<method>`, `shot`, or `meh-phone` test would have verified the change in a fraction of the time.
- Relying only on Mac Catalyst (`./dev ios build`) missed an iOS-only missing import (`import MehPhone` in `ios/Meh/MessageField.swift`) that broke the iOS release archive; finishing Swift changes with `./dev ios build --phone` catches that without booting a simulator.
- Previously, build/test instructions and test traps lived at the bottom of `docs/ios.md`, mixed with product architecture and differences from desktop, with no decision matrix for targeted verification.

## Maintenance

- A new suite is added in `ios/UITests/` or a new screen in `ios/Meh/Shot.swift`: update the suite table or screen list in `SKILL.md` (and `scripts/ios.sh` usage if a screen/flag changed).
- An agent overtests or misses an iOS-only regression: tighten the matching row in "Pick the right check" and note the case in Evidence.
