# The iPhone app

A thin client: it reads, answers and starts threads, manages profiles, and signs in to connectors and extensions that
are there. SwiftUI in `ios/` only draws. The rest is the
desktop's own Rust, in [`meh-phone`](../crates/meh-phone) over `meh-client`: Swift sends it an `Ask` as JSON and hears events back, in `Gateway.swift`. The conversation is [`web/conversation`](../web/conversation) in
a `WKWebView`. [DESIGN.md](../DESIGN.md#the-same-in-every-app) says what looks the same.

## Where it differs from the desktop

On purpose. Anything else that differs is a bug.

| | iPhone |
| --- | --- |
| **Layout** | The sidebar slides over a thread. From 600 points wide it's a column, on an iPad or a Mac too. A Duo has its buttons down the side where iOS puts its bars. Closed, it shows the last step of threads › thread › changes, and open, the last two. Half folded, nothing sits on the crease. No tab bar, no swipe between threads |
| **The panel** | Changes, files, attachments and live screens, on a sheet or beside the thread. A changed file unfolds in place, and long lines wrap. Settings that manage something say that it's on your computer |
| **A typed answer while the gateway is away** | It's tried, and comes back if it failed. The app has often only just been opened |
| **A message's time and copy** | No time. Hold the text, and Copy message is in the menu that selects it |
| **Send while you dictate** | Stops, waits for the last words and sends |
| **An agent is working** | Light runs through the words. A small empty circle looks like something to tick |
| **Pairing** | By camera, or a pasted `meh://pair/` link. Nobody types a code |
| **Enter** | Always starts a new line |
| **Traces** | [None](telemetry.md#what-there-is) |

## What iOS does that you wouldn't guess

- **Any change to the scroll position ends a fling,** on iOS 26. So while a finger or a fling moves the page, `scroll.ts`
  takes the difference from a margin, and settles it once it's still.
- **A suspended app looks connected.** It ends its own connection after 20 seconds, so the gateway doesn't ring a phone
  that can't hear. A locked iPhone doesn't ring until there's a relay:
  [#219](https://github.com/dcramer/meh/issues/219).
- **The GPU is refused in the background.** The speech model is let go then, and the text is made once the app is back.
- **SwiftUI's `TextField` never offers Paste for a picture.** So the message field is our own `UITextView`.
- **Rust can't find the time zone** and takes UTC. The app tells it.
- **Apps hear only "iPhone" as the device's name.** Apple's models are in `meh-phone/src/naming.rs`. Add new ones each autumn.
- **A notification has at most four actions,** and an answer given there goes only to the question it showed.
- **An icon that Rust names** needs its drawing in `Assets.xcassets/Icons`.

An answer is never sent again by itself, because the question may have changed. What's typed is saved in `drafts.json`, never
sent to the gateway, and kept out of backups with the key and the outbox.

## Pages in the conversation aren't trusted

WebKit leaves ways out that a page's policy doesn't close. `PageView.swift` closes them: all network goes through
`meh_client::fence`, a proxy that refuses every host a connector didn't name; a content rule refuses addresses that are
numbers, since iOS goes around the proxy for those; WebRTC is deleted before scripts run; and only the main frame is
listened to. `FrameTests` runs [`escape.mjs`](../scripts/look/escape.mjs), which tries them all. Add any other way you find.

## Building and checking it

Use the [`ios` skill](../.agents/skills/ios/SKILL.md) and `./dev ios` (never `xcodebuild`).

## Once per Mac, by a person

- Xcode, and an Apple Development certificate in the login keychain.
- `sudo automationmodetool enable-automationmode-without-authentication` and `sudo DevToolsSecurity -enable`.
- The program that agents run under, in **System Settings > Privacy & Security**, under Device Control and Data Access.
