---
name: release
description: Signs and notarizes macOS builds (mehd, meh.app, DMG) and uploads iOS builds to TestFlight on a Mac using ~/meh_secrets.env or local Apple credentials. Use when asked to sign a Mac binary or DMG, notarize a Mac build, release or upload to TestFlight, load meh_secrets.env, configure a Mac or GitHub secrets for signing and releasing, or verify macOS code signing.
---

# Release and sign on macOS

Use this skill for signed & notarized macOS builds (`./dev package mac --sign`) and iOS TestFlight uploads
(`./dev ios testflight`). See [`docs/releasing.md`](../../../docs/releasing.md) for full details.

## Rules

- **Never print, log, or commit secrets.** Do not run `cat`, `env`, `printenv`, `set -x`, or paste values from
  `~/meh_secrets.env`, `.p8`, or `.p12` files.
- **Ask the user before** creating git tags, publishing a GitHub release, or triggering `.github/workflows/release.yml`.
- **Never touch the user's running meh** (`~/.meh`, `~/.local/bin/mehd`, port 7433).

## 1. Check and load `~/meh_secrets.env`

If the user gave a secrets file at another path, move it to `~/meh_secrets.env` and restrict permissions first:

```sh
chmod 600 ~/meh_secrets.env
```

Check that required keys are present and have no `<PASTE_...>` placeholders — without printing values:

```sh
sh -eu -c '
  sh -n ~/meh_secrets.env
  set -a && . ~/meh_secrets.env && set +a
  for key in MAC_CERTIFICATE MAC_CERTIFICATE_PASSWORD APPLE_KEY APPLE_KEY_ID APPLE_ISSUER MEH_SENTRY_DSN MEH_GITHUB_APP SENTRY_AUTH_TOKEN; do
    eval "val=\${$key:-}"
    case "$val" in
      "" | "<"*) echo "missing or placeholder: $key" ;;
      *) echo "ok: $key" ;;
    esac
  done
'
```

If a key is missing or still a placeholder, tell the user which key name needs to be filled in and stop.

Because environment variables do not persist across separate shell commands, load `~/meh_secrets.env` inside the same
shell invocation as every build or release command:

```sh
set -a && . ~/meh_secrets.env && set +a
```

### Optional one-time clone and GitHub setup

Save the non-secret built-in settings on this clone (so plain `./dev` commands have them too):

```sh
sh -eu -c '
  set -a && . ~/meh_secrets.env && set +a
  git config meh.sentryDsn "$MEH_SENTRY_DSN"
  git config meh.githubApp "$MEH_GITHUB_APP"
'
```

Only when the user asks to configure GitHub Actions secrets on `dcramer/meh`:

```sh
sh -eu -c '
  set -a && . ~/meh_secrets.env && set +a
  for name in MAC_CERTIFICATE MAC_CERTIFICATE_PASSWORD APPLE_KEY APPLE_KEY_ID APPLE_ISSUER; do
    eval "printf \"%s\" \"\$$name\"" | gh secret set "$name" -R dcramer/meh
  done
'
```

## 2. Preflight checks

Run these before compiling so missing tools fail in seconds:

- **macOS host:** `uname -s` must be `Darwin`.
- **For macOS signing (`./dev package mac --sign`):**
  - Needs `MAC_CERTIFICATE` + `MAC_CERTIFICATE_PASSWORD` (works even while the Mac screen is locked) OR a
    `Developer ID Application` certificate in the login keychain (`security find-identity -v -p codesigning`).
  - Needs `APPLE_KEY` (or `~/.appstoreconnect/private_keys/AuthKey_<id>.p8`), `APPLE_KEY_ID`, and `APPLE_ISSUER`.
- **For iOS TestFlight (`./dev ios testflight`):**
  - Needs Xcode (`xcodebuild -version`), `xcodegen` (`command -v xcodegen || brew install xcodegen`), and Rust iOS
    target (`rustup target list --installed | grep -qx aarch64-apple-ios || rustup target add aarch64-apple-ios`).
  - Needs an `Apple Development` certificate in the login keychain
    (`security find-identity -v -p codesigning | grep "Apple Development:"`). If missing, a human must sign into Xcode
    once (Settings > Accounts > Manage Certificates > `+` > Apple Development).
  - Needs `APPLE_KEY` / `APPLE_KEY_ID` / `APPLE_ISSUER`, `MEH_SENTRY_DSN`, and `SENTRY_AUTH_TOKEN`.

## 3. Build, sign, notarize, and verify the macOS package

```sh
sh -eu -c '
  set -a && . ~/meh_secrets.env && set +a
  ./dev package mac --sign
'
```

This builds `mehd`, `meh-app`, and `meh-speech`, signs them with Hardened Runtime + secure timestamp, creates
`target/packages/meh-mac-<chip>.dmg`, signs and notarizes the `.dmg` with the `.p8` key, staples it, and runs
`scripts/mac-verify.sh` (`codesign --verify --deep --strict`, Developer ID & team consistency, entitlements, system
libraries, unchanged `mehd` checksum, `xcrun stapler validate`, and `syspolicy_check`).

To verify an already-built DMG or standalone `mehd` binary:

```sh
scripts/mac-verify.sh --dmg target/packages/meh-mac-arm64.dmg
scripts/mac-verify.sh --binary tools.meh.mehd path/to/mehd-darwin-arm64
```

## 4. Release iOS to TestFlight

```sh
sh -eu -c '
  set -a && . ~/meh_secrets.env && set +a
  ./dev ios testflight
'
```

This builds `meh-phone` for `aarch64-apple-ios`, archives and uploads `tools.meh.phone` to App Store Connect using the
`.p8` key (build number = commit count), and uploads dSYMs to Sentry using `SENTRY_AUTH_TOKEN`. TestFlight finishes
processing in ~15 minutes.

## Troubleshooting

| Symptom | Fix |
| --- | --- |
| Keychain prompt or error on a locked Mac | Use `MAC_CERTIFICATE` + `MAC_CERTIFICATE_PASSWORD` from `~/meh_secrets.env` instead of the login keychain |
| `MAC_CERTIFICATE has no valid Developer ID Application certificate` | Wrong password, expired cert, wrong cert type, or `.p12` exported on OpenSSL 3 without `-legacy` |
| `Apple didn't accept ...` | Read the `notarytool log` JSON printed to stderr; fix the cited binary, entitlement, or dylib |
| `there's no Apple Development certificate` | Ask the user to add an Apple Development cert in Xcode (Settings > Accounts > Manage Certificates) |
| `Sentry didn't get the debug files` | Check `SENTRY_AUTH_TOKEN` in `~/meh_secrets.env` or have the user run `npx sentry@4.8.0 auth login` |
