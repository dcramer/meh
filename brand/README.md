# Brand

The name is always lowercase: meh. The moon is its icon. The sun is the moon by day.

[`scripts/icons.ts`](../scripts/icons.ts) draws everything here, so change that and run
`node scripts/icons.ts`. It needs Chrome, and `npm ci` in `web/site`.

| Here | For |
| --- | --- |
| `wordmark-on-dark.svg`, `wordmark-on-light.svg` | The name |
| `moon.svg`, `sun.svg` | Pictures, from about 100 pixels. Smaller, their lines run together |
| `face.svg` | One colour or small: a menu bar, a stamp |

| Colour | |
| --- | --- |
| `#161719`, with `#eceae6` on it | Night |
| `#f0b341`, with `#1b1c1e` on it | Day |

The name is set in Besley ExtraBold, and everything else in Geist. Both are in
[`crates/meh-app/fonts`](../crates/meh-app/fonts).

## Phones

There's no phone app yet. These are ready for when there is.

| | |
| --- | --- |
| `ios/icon.png` | The app and the App Store. iOS rounds it |
| `ios/icon-dark.png`, `ios/icon-tinted.png` | The same for a dark or tinted home screen. The dark one is also the front layer in Icon Composer |
| `android/foreground.png` | In front of `#161719`, at 108 dp. Android cuts the shape |
| `android/monochrome.svg` | Themed icons |
| `android/notification.svg` | Notifications, which only use its shape |
| `android/play-icon.png`, `android/play-feature.png` | Google Play |

## Elsewhere

| | |
| --- | --- |
| [`web/site/public`](../web/site/public) | The site: browser tabs, home screens, and `share.png` for links people share |
| [`crates/meh-app/icons`](../crates/meh-app/icons) | The app on Windows, macOS and Linux |
