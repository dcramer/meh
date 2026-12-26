# Releasing

Tags, releases and the Release workflow need the user's yes. What has to stay true about the files is in
[installers.md](installers.md).

## A release

1. On GitHub, choose **Actions > Release > Run workflow** on `main`. Leave both fields empty for the newest commit and
   the next minor version. After 0.4.0 that's 0.5.0. To choose another commit on `main`, paste its full hash. For fixes
   only, enter a version such as `0.4.1`. Resolve [#596](https://github.com/dcramer/meh/issues/596) before the first
   patch release. A device coming from a nightly can otherwise interrupt running agents.
2. GitHub opens an empty draft on that commit, then tests, builds and inspects the downloads. Read the run summary.
   Only the person chooses **Review deployments > release > Approve and deploy**. GitHub keeps the signed files for 14 days from upload.
3. GitHub signs the files and tries them on Linux x64 and Macs. Wait for **ready**. It compares GitHub's checksums
   with the files that passed and puts the signed notice in the draft last. The run keeps Linux screenshots in
   `tried-linux` for 14 days and Mac screenshots in `verified-macs` for 30 days.
   GitHub skips installation and updates on Windows and Linux on ARM. Before starting a release, Windows can be tried on a nightly
   with `mise release verify nightly`.
4. Follow the draft link from **ready**. Read and edit the proposed notes. They're what **Changelog** opens.
   Only the person clicks **Publish release**. Leave it a full release and the latest. Publishing makes the tag
   and fixes the files for good. Publishing an empty draft uses up the version and breaks new downloads.
5. **Offer** starts on publication. It checks the signed files and tag, puts the notice on `release-notice`,
   starts [TestFlight](#the-iphone-app) for Beta and checks the notice and downloads at meh.tools.

### If it stops halfway

- **Before signing**, a change to workflow files on `main` can keep GitHub from making the draft on an earlier commit.
  Use a newer commit. A new Release run replaces an empty draft. Before a new Release run, the person
  must publish a finished draft or delete a draft with files.
- **For an interruption**, use **Re-run failed jobs**. If only a check was wrong, fix it on `main`. Within 14 days
  run **Actions > Verify > Run workflow** on `main` with the number at the end of the original Release run's URL.
  It tries those same signed files on Linux and Macs and finishes the original draft. It never signs.
- **If ready stopped**, rerun the failed jobs. Matching files stay. If a file differs, have the person delete
  the draft and start a new Release run. Never publish a partially filled draft.
- **If someone published an empty draft**, have them delete that release on GitHub. Nobody was offered it.
  This restores downloads and lets Notice run again. The next release needs a new version.
- **If Offer stopped**, rerun it or run `mise release offer` on an up-to-date `main` with the tags and Docker on
  Linux x64. If a newer notice or a change to `notice.txt` intervened, review that change first. When the latest
  release should go out, [run Notice](#changing-something-without-a-release), then rerun Offer to finish.
  If only TestFlight failed, rerun its own job.
- **To withdraw a release**, set `version` in `notice.txt` to the previous version and [run Notice](#changing-something-without-a-release).
  People who already updated keep their version.

### When GitHub can't build it

If Actions can't build, use the same scripts on your computers. Drafts and publishing still need GitHub.
With permission, tag the chosen commit on `main` and push the tag, for example `git tag v0.5.0 && git push origin v0.5.0`.
Check out that tag on every computer. Prepare the notes in a separate file following the
[guide](../release-notes/README.md). Run `mise setup`, `gh auth login` and `mise x -- sentry auth login` on each computer.

| Where | What it needs |
| --- | --- |
| Linux x64, also in WSL | Docker without `sudo`, `/dev/kvm`, 24 GB of memory, 45 GB free |
| Mac with Apple silicon | [Apple signing](#signing-and-releasing-from-a-mac), macOS 14 or newer, `brew install openai/tools/tart`, 80 GB free |
| Linux ARM or the same Mac | Docker for ARM |

Copy the whole folder between computers after each step and compare the SHA-256 sums.

```bash
mise release mac ~/meh-0.5.0
mise release apps ~/meh-0.5.0
mise release apps ~/meh-0.5.0
mise release verify ~/meh-0.5.0 inspect
scripts/release-here.sh draft ~/meh-0.5.0 ~/notes.md ~/primary-key.pem
```

Run `mac` on the Mac, `apps` first on ARM and then on Linux x64, and `inspect` on Linux x64. Only the person runs
`draft` in their terminal with the key. That leaves the signed notice in the folder, outside the draft.

Run `mise release verify ~/meh-0.5.0` on both Linux x64 and the Mac with that folder. Copy the Mac's `mac.json` and
pictures to Linux in `~/meh-0.5.0.verified`. Run `mise release ready ~/meh-0.5.0` there and check `pictures.html`.
After the person publishes, run `mise release offer ~/meh-0.5.0` on `main`. Without a notice in the release,
automatic Offer does nothing. The local command needs both verification records and starts TestFlight for Beta.

For a notice alone, the person can run `scripts/release-here.sh notice ~/primary-key.pem`. This signs and publishes it.

If a GPUI update changed the Windows app's shaders, `scripts/windows.sh` stops and says how to compile them again.

`cargo update` leaves out versions under 3 days old. For a fix that can't wait, set
`CARGO_RESOLVER_INCOMPATIBLE_PUBLISH_AGE=allow`.

### The iPhone app

Offer starts `gh workflow run testflight.yml -f ref=v0.5.0 -f to=beta` for 0.5.0. On a Mac with the tag checked out,
`mise ios testflight beta` does the same. It builds it, uploads it, waits until Apple has processed it, and gives it to the
testers in `Beta`, with the release notes. Apple reviews the first build of a version before outside testers get it. A release's
number at Apple ends in `.1`, so it's never taken for a nightly of the same commit. If Apple already has a higher build
of any version, the Beta job stops before building. Beta keeps the newer one.

## A nightly

GitHub makes one every night, on its own schedule in [`nightly.yml`](../.github/workflows/nightly.yml), and
`gh workflow run nightly.yml` is only for when the person wants one sooner. It does nothing if `main` hasn't moved since the last one. Otherwise it runs a release's checks, builds
the same files, signs them with the nightly key, inspects them, and publishes a pre-release. Only then does it offer it, by
replacing `notice` on the branch `nightly-notice`, since a published release can't change. If anything fails before that, people
keep the last one. Then the iPhone app goes to TestFlight. If only that fails, computers have the nightly and phones don't. Only
`mise release verify nightly` tries one in the VMs. Run it before a release to catch changes to setup that the checks missed.

However a run ends early, also by hand, what's missing runs again by itself, 3 times in all, or until the same tests failed twice in
a row. If that isn't enough, GitHub opens the issue "Nightlies don't get through", and closes it once one works.

**To stop a bad nightly,** add `nightly none` to [`notice.txt`](../scripts/notice.txt), then
[run Notice](#changing-something-without-a-release). Gateways stop taking nightlies on their next check. Who has it
keeps it until the next release or nightly. So fix `main`, let the next nightly get out, and only then take the line away again:
before that, it would offer the bad one again.

## Builds between releases

`scripts/version.sh` gives every build a number, so of any two one is newer: `0.5.0-dev.131+698edcc` is made from the 131st
commit of `main`, on the way to 0.5.0. A branch has the number of the commit it left `main` at. What follows `+` says which
code it is, not which is newer. A release has a number too, and phones show it behind the version.

## Changing something without a release

Every gateway and app reads the signed `meh.tools/releases/notice` every 15 minutes. 0.1.0 and the first nightly do every 6 hours.
Change [`notice.txt`](../scripts/notice.txt), push that to `main`, then run `gh workflow run notice.yml`. Its page shows what gets
signed. Only the person approves it. The workflow writes the signed notice directly to `release-notice`.
If the text changes while approval is pending, signing stops. Run Notice again and review the new text.

| Line | Meaning |
| --- | --- |
| `version latest` | The version on offer. To withdraw a release, name the one before. Who has the new one keeps it |
| `agent codex 0.200.3` | The newest version meh installs of an agent. Nobody goes back to an older one |
| `command gh 2.108.0` | The newest version of a command that agents get. A newer one is taken back |
| `nightly none` | Offers no nightly to anybody, [whatever its number](#a-nightly) |
| `reports none` | Where reports go, instead of the address that was built in |

It only chooses between things a release already allows. It never says what to run, where to get it or whose signature
counts, and can't turn reports on.

## Switching the site to the notice branch

Do this once, **before landing the redirect**. Keep release and notice changes off `main` until the switch is complete.
With permission, copy the exact Git blob that the site serves to an independent branch. In a checkout with the old site
still on `origin/main`, run these commands in Bash.

```bash
set -euo pipefail
git fetch origin main
blob=$(git rev-parse origin/main:web/site/public/releases/notice)
compare_notice() {
  curl -fsSL "$1" | cmp - <(git cat-file blob "$blob")
}
compare_notice https://meh.tools/releases/notice
tree=$(printf '100644 blob %s\tnotice\n' "$blob" | git mktree)
seed=$(git commit-tree "$tree" -m "chore(release): Keep the current signed notice")
git push origin "$seed:refs/heads/release-notice"
compare_notice https://raw.githubusercontent.com/dcramer/meh/release-notice/notice
git fetch origin main
test "$blob" = "$(git rev-parse origin/main:web/site/public/releases/notice)"
```

Stop on any difference. Once the bytes match, land the redirect and removal of the static file together.
After the production deployment, check that `curl -fsSI https://meh.tools/releases/notice` points to that raw URL
and run `compare_notice https://meh.tools/releases/notice` in the same shell. Only then offer another notice.

## What's set up once

| What | Where |
| --- | --- |
| **Two release keys.** The first signs on GitHub, for `main` only, each time after the person approved it. Their own copy has a passphrase. The spare is kept offline | Both public halves in [`release-keys.txt`](../scripts/release-keys.txt), secret `MEH_RELEASE_KEY` in the environment `release` |
| **Two nightly keys.** The first signs on GitHub, for `main` only. The spare is kept offline | Both public halves in [`nightly-keys.txt`](../scripts/nightly-keys.txt), secret `MEH_NIGHTLY_KEY` in the environment `nightly` |
| **Apple certificate,** a "Developer ID Application" `.p12` | Secrets `MAC_CERTIFICATE` (base64), `MAC_CERTIFICATE_PASSWORD` in the environment `apple`, for `main` only |
| **App Store Connect API key,** a team key (Admin role) `.p8` | Secrets `APPLE_KEY` (the `.p8` file, or base64), `APPLE_KEY_ID`, `APPLE_ISSUER` in the environment `apple` |
| **OpenAI API key** for proposed release and nightly notes. Without it, that's a list of commit titles | Secret `OPENAI_API_KEY` in the environment `nightly-notes`, for `main` only |
| **Signed notices** served through the temporary redirects at meh.tools | File `notice` on `release-notice` for releases and `nightly-notice` for nightlies |
| **Sentry project** that stores no IP addresses | Variable `MEH_SENTRY_DSN`, secret `SENTRY_AUTH_TOKEN` for debug files |
| **GitHub OAuth app,** with the callback `http://127.0.0.1/auth/callback` and device flow off. Its secret is in every download, so it isn't one | Variable `MEH_GITHUB_APP`: client ID, space, client secret |
| **Sentry app,** a public one with the callback `http://127.0.0.1/auth/callback`. It has no secret | Variable `MEH_SENTRY_APP`: client ID |

All but the public halves are in no file here, so a fork never uses ours. A release stops if one is missing, except the
OpenAI key. The last three
can be `none`. Never lose both release keys: no installed meh could update again.

To make both keys:

```bash
for name in primary-key spare-key; do
  openssl ecparam -name prime256v1 -genkey -noout | openssl ec -aes256 -out ~/$name.pem
done
for name in primary-key spare-key; do scripts/release.sh --public ~/$name.pem; done > scripts/release-keys.txt
scripts/release.sh --check "$(cat scripts/release-keys.txt)"
key=$(openssl ec -in ~/primary-key.pem) && printf '%s\n' "$key" | gh secret set MEH_RELEASE_KEY -R dcramer/meh --env release; unset key
```

The last line gives GitHub a copy without the passphrase. **Set up the environment `release` before that:** the person as its
required reviewer, only the branch `main`, and no way for admins to go around either. Whoever has this key can send an update to
every installed meh.

**If the first is lost or stolen,** the spare takes its place, a new one becomes the spare, and a new version goes out
right away. A device trusts the old key until it has that version, and one that misses two such changes has to be
installed again.

Your own builds take the DSN and both apps from this clone's git settings: `meh.sentryDsn`, `meh.githubApp` and
`meh.sentryApp`. What's missing there comes from GitHub the first time, if `gh` is signed in. A variable in the terminal
goes first.

## Signing and releasing from a Mac

One App Store Connect team key (`.p8`, Admin role, from **App Store Connect > Users and Access > Integrations**) covers
both iOS TestFlight uploads (even while the screen is locked) and macOS notarization. It can do what an admin can.

### From a secrets env file

If you were given a `meh_secrets.env` file, keep it outside the repo at `~/meh_secrets.env` with `chmod 600` (never
print or commit it). It holds:

- `MAC_CERTIFICATE` (base64 `.p12` Developer ID Application certificate) and `MAC_CERTIFICATE_PASSWORD`
- `APPLE_KEY` (base64 or raw `.p8`), `APPLE_KEY_ID`, and `APPLE_ISSUER`
- `MEH_SENTRY_DSN`, `MEH_GITHUB_APP` and `MEH_SENTRY_APP` (optional `SENTRY_AUTH_TOKEN` if not already logged into Sentry)

Install it once on this Mac — skipping anything already configured so existing settings and tokens are never
overridden:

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

After that, `mise package mac --sign` and `mise ios testflight team` work directly without loading `~/meh_secrets.env`
each time. (On a locked Mac where the login keychain can't be unlocked, pass `MAC_CERTIFICATE` and
`MAC_CERTIFICATE_PASSWORD` in the environment instead.)

To push any missing Apple signing secrets to GitHub Actions (skips secrets already set):

```sh
sh -eu -c '
  set -a && . ~/meh_secrets.env && set +a
  existing=$(gh secret list -R dcramer/meh --env apple --json name -q ".[].name")
  for name in MAC_CERTIFICATE MAC_CERTIFICATE_PASSWORD APPLE_KEY APPLE_KEY_ID APPLE_ISSUER; do
    printf "%s\n" "$existing" | grep -qx "$name" && continue
    eval "val=\${$name:-}"
    [ -n "$val" ] || continue
    printf "%s" "$val" | gh secret set "$name" -R dcramer/meh --env apple
  done
'
```

### Setting up from scratch with a `.p8` key

Assuming you have `AuthKey_<key ID>.p8`, its key ID and issuer ID:

1. **Install the `.p8` key** (or pass `APPLE_KEY_ID`, `APPLE_ISSUER`, and `APPLE_KEY_PATH` or `APPLE_KEY` in the
   environment / a profile):

   ```sh
   mkdir -p -m 700 ~/.appstoreconnect/private_keys
   mv ~/Downloads/AuthKey_<key ID>.p8 ~/.appstoreconnect/private_keys/
   chmod 600 ~/.appstoreconnect/private_keys/AuthKey_<key ID>.p8
   git config meh.appleKey <key ID>
   git config meh.appleIssuer <issuer ID>
   ```

2. **Set the built-in settings and Sentry upload auth** (run `git config` above for `meh.sentryDsn`,
   `meh.githubApp` and `meh.sentryApp`):

   ```sh
   mise x -- sentry auth login
   ```

   Or set `SENTRY_AUTH_TOKEN` in the environment.

3. **For iOS TestFlight (`mise ios testflight team` or `beta`):**
   - Install Xcode, and run `mise setup`.
   - It needs the `.p8` key. Apple keeps the certificate that signs the app, so there's none on this Mac.
   - Run it on a commit that's on `main`. Apple takes each build number once.
   - **Inviting external TestFlight testers** (uses the same `.p8` key from `~/meh_secrets.env` / `git config`):

     ```sh
     mise ios invite person@example.com [another@example.com ...]
     mise ios invite --list
     ```

     Testers are added to the **`Beta`** external group (`--group <name>` picks another). You can also add testers in
     **App Store Connect > meh.tools > TestFlight > Beta > +**. For Apple Beta App Review, demo mode works without a
     gateway by tapping **Paste a link instead** on the pairing screen and entering `meh://demo`.

4. **For signed and notarized macOS builds (`mise package mac --sign`):**
   - The `.p8` key handles notarization, but `codesign` still needs a **Developer ID Application** certificate and its
     private key.
   - **If the team already has the `.p12`:** import it into your login keychain (or pass `MAC_CERTIFICATE` as base64
     `.p12` and `MAC_CERTIFICATE_PASSWORD` in the environment, which also works while the screen is locked):

     ```sh
     security import cert.p12 -k ~/Library/Keychains/login.keychain-db -T /usr/bin/codesign
     ```

   - **If nobody has created one yet** (requires the Apple Developer **Account Holder**):
     1. Generate a private key and CSR:

        ```sh
        openssl req -new -newkey rsa:2048 -nodes -keyout key.pem -out cert.csr -subj "/CN=meh"
        ```

     2. In Apple Developer > Certificates > **+** > **Developer ID Application**, upload `cert.csr` and download
        `developerID_application.cer`.
     3. Bundle it into a password-protected `.p12` (keep the `.p12` and password in the team vault — Apple limits how
        many Developer ID certificates a team can create):

        ```sh
        openssl x509 -inform DER -in ~/Downloads/developerID_application.cer -out cert.pem
        openssl pkcs12 -export -legacy -inkey key.pem -in cert.pem -out cert.p12
        ```

     4. Import `cert.p12` as above and delete `key.pem`, `cert.csr`, `cert.pem` and `developerID_application.cer`.
   - Run `mise package mac --sign`. It signs `mehd`, `meh-speech`, `meh.app` and the `.dmg`, notarizes with the `.p8`
     key, staples the `.dmg`, and verifies the signatures, entitlements, libraries, staple and Gatekeeper policy.

## Before anybody uses it

- Try what nobody has seen working: mehd on Linux on ARM, mehd as a service, a
  profile with an API key, and a thread that pauses at a real limit.
- Put the licenses of what meh is built from in the downloads.
- Settle what's [open in the makers' terms](terms.md#open).
- Sign the Windows installer.
