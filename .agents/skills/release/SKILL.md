---
name: release
description: Makes a whole meh release (every app and mehd, signed, as a draft on GitHub), signs and notarizes macOS builds (mehd, meh.app, DMG) and uploads iOS builds to TestFlight on a Mac using ~/meh_secrets.env or local Apple credentials. Use when asked to make, build or upload a release, sign a Mac binary or DMG, notarize a Mac build, release or upload to TestFlight, load meh_secrets.env, configure a Mac or GitHub secrets for signing and releasing, or verify macOS code signing.
---

# Release and sign on macOS

Use this skill for signed & notarized macOS builds (`./dev package mac --sign`) and iOS TestFlight uploads
(`./dev ios testflight`). See [`docs/releasing.md`](../../../docs/releasing.md) for full details.

## Rules

- **Never print, log, or commit secrets.** Do not run `cat`, `env`, `printenv`, `set -x`, or paste values from
  `~/meh_secrets.env`, `.p8`, or `.p12` files.
- **Never override existing config or env vars.** If the user already configured `meh.*` in git config, an existing
  `.p8` file, a `Developer ID Application` cert in their keychain, or `SENTRY_AUTH_TOKEN` / Sentry login, keep what
  they have.
- **Ask the user before** creating git tags, publishing a GitHub release, or triggering `.github/workflows/release.yml`.
- **Never touch the user's running meh** (`~/.meh`, `~/.local/bin/mehd`, port 7433).

## A whole release

Follow [the playbook](../../../docs/releasing.md#a-release). `./dev release` has three steps, and each computer can do
those it has the tools for. If the computers are meh devices, start a thread on each one, give it only its step, and pass
the folder on as files or with `scp`. Making the draft and publishing it each need the user's yes.

## 1. One-time install from `~/meh_secrets.env`

If the user gave a secrets file at another path, move it to `~/meh_secrets.env` and set `chmod 600` first.

Check that expected keys in `~/meh_secrets.env` are present and have no `<PASTE_...>` placeholders — without printing
values (`SENTRY_AUTH_TOKEN` is optional and not required in the file):

```sh
sh -eu -c '
  sh -n ~/meh_secrets.env
  set -a && . ~/meh_secrets.env && set +a
  for key in MAC_CERTIFICATE MAC_CERTIFICATE_PASSWORD APPLE_KEY APPLE_KEY_ID APPLE_ISSUER MEH_SENTRY_DSN MEH_GITHUB_APP MEH_SENTRY_APP; do
    eval "val=\${$key:-}"
    case "$val" in
      "" | "<"*) echo "missing or placeholder: $key" ;;
      *) echo "ok: $key" ;;
    esac
  done
'
```

Install once into this clone's `git config`, `~/.appstoreconnect/private_keys/`, and the login keychain — skipping
anything already set so nothing is overridden:

```sh
sh -eu -c '
  chmod 600 ~/meh_secrets.env
  set -a && . ~/meh_secrets.env && set +a
  set_if_missing() {
    git config "$1" > /dev/null 2>&1 || [ -z "${2:-}" ] || git config "$1" "$2"
  }
  set_if_missing meh.sentryDsn "${MEH_SENTRY_DSN:-}"
  set_if_missing meh.githubApp "${MEH_GITHUB_APP:-}"
  set_if_missing meh.sentryApp "${MEH_SENTRY_APP:-}"
  set_if_missing meh.appleKey "${APPLE_KEY_ID:-}"
  set_if_missing meh.appleIssuer "${APPLE_ISSUER:-}"
  if [ -n "${APPLE_KEY:-}" ] && [ -n "${APPLE_KEY_ID:-}" ]; then
    mkdir -p -m 700 ~/.appstoreconnect/private_keys
    p8="$HOME/.appstoreconnect/private_keys/AuthKey_$APPLE_KEY_ID.p8"
    if [ ! -f "$p8" ]; then
      (
        umask 077
        case "$APPLE_KEY" in
          *"BEGIN PRIVATE KEY"*) printf "%s\n" "$APPLE_KEY" > "$p8" ;;
          *) printf "%s" "$APPLE_KEY" | base64 --decode > "$p8" ;;
        esac
      )
    fi
  fi
  if [ -n "${MAC_CERTIFICATE:-}" ] && [ -n "${MAC_CERTIFICATE_PASSWORD:-}" ] &&
     ! security find-identity -v -p codesigning | grep -q "\"Developer ID Application: "; then
    p12=$(mktemp)
    trap "rm -f \"$p12\"" EXIT
    (umask 077 && printf "%s" "$MAC_CERTIFICATE" | base64 --decode > "$p12")
    security import "$p12" -k ~/Library/Keychains/login.keychain-db -P "$MAC_CERTIFICATE_PASSWORD" -T /usr/bin/codesign
  fi
'
```

After this one-time install, `./dev package mac --sign` and `./dev ios testflight` work directly without loading
`~/meh_secrets.env` on every run.

### Optional GitHub Actions secrets setup

Only when the user asks to configure GitHub Actions secrets on `dcramer/meh` (skips any secret already set on the
repo):

```sh
sh -eu -c '
  set -a && . ~/meh_secrets.env && set +a
  existing=$(gh secret list -R dcramer/meh --json name -q ".[].name")
  for name in MAC_CERTIFICATE MAC_CERTIFICATE_PASSWORD APPLE_KEY APPLE_KEY_ID APPLE_ISSUER; do
    if printf "%s\n" "$existing" | grep -qx "$name"; then
      echo "already set on GitHub, skipping: $name"
      continue
    fi
    eval "val=\${$name:-}"
    [ -n "$val" ] || continue
    printf "%s" "$val" | gh secret set "$name" -R dcramer/meh
  done
'
```

## 2. Preflight checks

Run these before compiling so missing tools fail in seconds:

- **macOS host:** `uname -s` must be `Darwin`.
- **For macOS signing (`./dev package mac --sign`):**
  - Needs a `Developer ID Application` certificate in the login keychain
    (`security find-identity -v -p codesigning | grep "Developer ID Application:"`), or `MAC_CERTIFICATE` +
    `MAC_CERTIFICATE_PASSWORD` in env when the screen is locked.
  - Needs `meh.appleKey` + `meh.appleIssuer` + `~/.appstoreconnect/private_keys/AuthKey_<id>.p8` (or `APPLE_KEY*` env
    vars).
- **For iOS TestFlight (`./dev ios testflight`):**
  - Needs Xcode (`xcodebuild -version`), `xcodegen` (`command -v xcodegen || brew install xcodegen`), and Rust iOS
    target (`rustup target list --installed | grep -qx aarch64-apple-ios || rustup target add aarch64-apple-ios`).
  - Needs `meh.appleKey` + `meh.appleIssuer` + `.p8` file (Xcode makes the certificate with it), `meh.sentryDsn`, and
    Sentry auth (already logged in or `SENTRY_AUTH_TOKEN` set).

## 3. Build, sign, notarize, and verify the macOS package

```sh
./dev package mac --sign
```

*(If the Mac's screen is locked and login keychain access fails, load only `MAC_CERTIFICATE` and
`MAC_CERTIFICATE_PASSWORD` from `~/meh_secrets.env` without overriding existing env vars:)*

```sh
sh -eu -c '
  while IFS= read -r line; do
    case "$line" in
      MAC_CERTIFICATE=* | MAC_CERTIFICATE_PASSWORD=*)
        key=${line%%=*}
        eval "[ -n \"\${$key+set}\" ] || export $line"
        ;;
    esac
  done < ~/meh_secrets.env
  ./dev package mac --sign
'
```

This builds `mehd`, `meh-app`, and `meh-speech`, signs them with Hardened Runtime + secure timestamp, creates
`target/packages/meh-mac-<chip>.dmg`, signs and notarizes the `.dmg` with the `.p8` key, staples it, and runs
`scripts/mac-verify.sh` (`codesign --verify --deep --strict`, Developer ID & team consistency, entitlements, system
libraries, unchanged `mehd` checksum, `xcrun stapler validate`, and Gatekeeper's answer).

To verify an already-built DMG or standalone `mehd` binary:

```sh
scripts/mac-verify.sh --dmg target/packages/meh-mac-arm64.dmg
scripts/mac-verify.sh --binary tools.meh.mehd path/to/mehd-darwin-arm64
```

## 4. Release iOS to TestFlight

```sh
./dev ios testflight
```

This builds `meh-phone` for `aarch64-apple-ios`, archives and uploads `tools.meh.phone` to App Store Connect using the
`.p8` key (build number = commit count), and uploads dSYMs to Sentry. TestFlight finishes processing in ~15 minutes.

## Troubleshooting

| Symptom | Fix |
| --- | --- |
| Keychain prompt or error on a locked Mac | Pass `MAC_CERTIFICATE` + `MAC_CERTIFICATE_PASSWORD` from `~/meh_secrets.env` in env so `./dev package mac --sign` uses a temp keychain |
| `MAC_CERTIFICATE has no valid Developer ID Application certificate` | Wrong password, expired cert, wrong cert type, or `.p12` exported on OpenSSL 3 without `-legacy` |
| `Apple didn't accept ...` | Read the `notarytool log` JSON printed to stderr; fix the cited binary, entitlement, or dylib |
| `Sentry didn't get the debug files` | Set `SENTRY_AUTH_TOKEN` or have the user run `npx sentry@4.8.0 auth login` |
