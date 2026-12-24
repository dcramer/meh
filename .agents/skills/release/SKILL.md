---
name: release
description: Run a meh release from the version to the site - build, sign, verify in throwaway VMs, draft and offer it. Also nightlies, signing and notarizing Mac builds, and TestFlight. Use when asked to make, build, verify or publish a release or its installers, check, fix or take back a nightly, ask which channel a build goes to, sign or notarize a Mac build, upload to TestFlight, load meh_secrets.env, or set up a Mac or GitHub for signing.
---

# Release meh

[`docs/releasing.md`](../../../docs/releasing.md) has the steps, their commands and what each computer needs. Read it first. This says
who does what, what counts as proof, and what goes wrong.

## Rules

- **Ask before each of these, every time:** pushing a tag, running the Release, Notice or TestFlight workflow, publishing the draft,
  uploading to TestFlight. A yes to one isn't a yes to the next. Being asked for a TestFlight build is a yes to one for the team,
  and publishing a release to its own for Beta: say so when you ask them to publish.
- **Only the person approves signing.** The Release and Notice workflows wait for them on GitHub before they get the release key.
  You're signed in to GitHub as them, so you could approve it too: never do, not with `gh api` or a browser either, and also not if they
  say yes here. Give them the link to the run. Never open, copy or try the key, and never ask for its passphrase.
- **Release files are only installed in the VMs.** Never on a computer somebody uses, also not to check quickly. Never touch `~/.meh`,
  `~/.local/bin/mehd`, `/Applications/meh.app` or port 7433.
- **What was verified is what gets published.** Don't rebuild or replace a file after `verify`. If one has to change, it's the next
  version.
- **Never print, log or commit secrets,** such as what's in `~/meh_secrets.env`, a `.p8` or a `.p12`. Keep settings that are there
  already.
- **A check that didn't run isn't a pass.** Say which failed, which were blocked and why.

## Which channel

People choose Stable or Nightly in the app, one for all their devices. The build number, `scripts/version.sh --build`, says which
of two builds is newer, not the name.

| | What it is | How it gets out | iPhone |
| --- | --- | --- | --- |
| **Stable** | A release, `0.2.0` | The steps below | TestFlight for `beta`, and later the App Store, with the build of the tag |
| **Nightly** | `main` as it is, `0.2.0-dev.1500` | GitHub makes and signs it. In a VM, only `mise release verify nightly` tries it | TestFlight for `beta`, in the same run |
| **Dev** | Somebody's own build | `mise install-meh`, only to their own devices. Never part of a release | `mise ios device`, or [TestFlight for `team`](#only-a-mac-build-or-testflight) from `main` |

A fix lands on `main` first, also for a release: both are only built from there.

## A release

Follow the steps in `docs/releasing.md`, with this in addition.

**Before the tag**

- Run `mise audit-packages` days before. A fix for what it finds needs time, and a full round of checks.
- See that the computer that verifies has what it needs, before you build: `mise setup --check`, `docker info` on Linux,
  `gh auth status`, free disk, nothing else building, and that Linux won't fall asleep. A Mac stays awake by itself while it verifies. For signing,
  `gh secret list --env release` has to name `MEH_RELEASE_KEY`.
- Write the notes as [the guide](../../../release-notes/README.md) says, which a nightly's follow too, and like
  [0.2.0's](../../../release-notes/0.2.0.md). Read every commit in `git log v$(scripts/verify/previous.sh <version>)..`, and take each
  claim from the code, not from a commit's title. Only a release also has these:
  - **Above the sections,** what it brings in a sentence or two, and that it's still a beta.
  - **What's missing,** as the last section: what doesn't work yet, from the open issues, with a link to each. What the VMs show comes
    later, so it's added then.
  - **At the end,** where to get meh and where to tell us that something's broken.

- **Write a post too,** in the tone of the notes: the two or three things people would switch or update for, without hashtags or emoji.
  It has at most 240 characters, counted with its link, `https://github.com/dcramer/meh/releases/tag/v<version>`. Keep it in no file.
- Show the person the notes and the post together, before the tag.
- `mise test --clean` runs on the commit that gets the tag, with the notes in it. What lands later goes in the next version.

**Build and sign**

- If a job before signing fails, read its log. `gh run rerun <run> --failed` is only for what failed by chance. Anything in the code
  needs another version, since the tag is out.
- Then say what the inspection found, and give the person the link to the run. They choose **Review deployments**, `release` and
  **Approve and deploy**, within 14 days. After that the built files are gone.
- If the job that signs stops halfway, look at what's on GitHub before anybody runs it again: it refuses while there's a draft, and
  only the person deletes one. A draft without the artifact `signed` can't be verified: they delete it, and approve
  `gh run rerun <run> --failed`.
- [Build it here](../../../docs/releasing.md#when-github-cant-build-it) only if GitHub is down or stuck for hours, and the person agrees.
  `draft` then needs their key and passphrase, so they run it in their own terminal. Give them every line to paste, from `cd` on.

**Verify**

- The Release run tries the Mac apps by itself once it's signed. Linux and Windows run here at the same time, on the tag. If the verifier
  itself needed a fix since, use a newer commit of `main`, and say so in the report. It takes about 20 minutes, and the first time much
  longer, to make the VM images.
- Only if GitHub's Macs can't, use a Mac of the person's: start a thread there, and give it only the exact commit, the folder, and what it
  may not touch. If that Mac is busy, the checks run out of time.
- Keep the folder that was signed until the release is offered: GitHub deletes its copy after 14 days.
- **Look through `<folder>.verified/pictures.html`.** It has each screen beside the last release's, what changed most first. The
  scripts know that a button is there and painted, not that it looks right. Compare with [`DESIGN.md`](../../../DESIGN.md) if
  something seems off.
- Report what passed, failed and was blocked, with the pictures that matter, and what [can't be tried](#what-this-cant-try). If something
  failed or was blocked, say not to publish it. If the notes promise too much, or the VMs showed that something's missing, correct
  both the file on `main` and the draft's text: `verify` compares them.

**Publish and offer**

- They publish it. From then on its files can't change any more.
- Run `mise release offer <folder>` right after, on `main`: `/install` and updates read the version from it. If it names a download that
  the site has no button for, land that on `main` first.
- Give the person the post again, ready to paste. They post it, never you.
- That also has GitHub give the iPhone app to everybody in Beta. Look at the log of that run: it says if the testers have it, or if
  Apple reviews it first. If it failed since Apple is still reviewing another build, run `offer` again once that's done. If a new notice
  had to be signed instead of `offer`, start the workflow [yourself](#only-a-mac-build-or-testflight).

## A nightly

- **Never stop or repeat one.** GitHub makes it every night, and tries again by itself. Only if the person asks for one now, and none is
  running: `gh workflow run nightly.yml`.
- **If one failed,** there's nothing to do until the issue "Nightlies don't get through" is there. Read the log it links to, and fix
  `main`. The next one brings it, and closes the issue.
- **What people get:** `curl -fsSL https://meh.tools/releases/nightly/notice` names the build. `gh run view <run>` says what the
  inspection found, and whether the testers have the iPhone app.
- **Taking one back** takes the release key, so the person approves it: [how](../../../docs/releasing.md#a-nightly). Never delete the
  pre-release instead: whoever is about to install it would only see an error.

## What this can't try

`results.json` and `mac.json` list under `notTried` what wasn't tried, such as Linux on ARM, `mehd` in WSL and, on GitHub's Macs, a restart. They don't mention a Windows computer without
WebView2, or updating from anything older than the last release. Put all of it in the report, and never call it tested. Somebody can try
it by hand on a computer where it can replace nothing.

## When a check fails

Read the report and `*-failed-*.png` before you run it again, and never repeat a check until it passes. Run only that part with
`mise release verify <folder> app`, `windows` for the Windows app, or `mac` on a Mac, find out if it's meh or the VM, and say which. A
fault in meh is an issue, and usually stops the release: let the person decide.

To work on the verifier, `mise x -- scripts/verify/practice.sh` makes two small releases for the computer it runs on, signed with keys of its own.
On a Mac it also has Apple notarize both, so ask first, and use `mac-command,mac-update`:

```sh
made=~/.cache/meh-dev/practice
mise x -- node scripts/verify/verify.mjs $made/releases/0.0.9 --version 0.0.9 --previous $made/releases/0.0.8 \
  --keys "$(cat $made/keys)" --report /tmp/verified --only command,update,windows,windows-update
```

## Only a Mac build, or TestFlight

| | |
| --- | --- |
| Signed and notarized Mac app | `mise package mac --sign` |
| Check one that's built | `scripts/mac-verify.sh --dmg <file>`, or `--binary tools.meh.mehd <file>` |
| iPhone app to TestFlight, only for the team | `gh workflow run testflight.yml -f ref=<whole commit of main> -f to=team`, or `mise ios testflight team` on a Mac |
| The same for everybody in Beta | `-f to=beta`, or `mise ios testflight beta` |

**A TestFlight build is for the team,** unless the person says it's for the beta, everybody or a release. If you can't tell, ask
which. The team is the internal group `Team`, which gets every other build too. Only the team's may be ahead of the last nightly, so
say if it needs a newer `mehd` than that. The commit has to be on `main`, and one whose `scripts/ios.sh` doesn't know
`testflight team` yet is refused.

Apple wants each build number of a version to be higher than the last. So make none for the team while a nightly is being made, which
the script checks, or from when a release's commit is chosen until `Cargo.toml` has the next version, which it doesn't.

For the first time on a Mac, follow [Signing and releasing from a Mac](../../../docs/releasing.md#signing-and-releasing-from-a-mac).

| Symptom | Fix |
| --- | --- |
| `MAC_CERTIFICATE has no valid Developer ID Application certificate` | Wrong password, expired, another kind of certificate, or a `.p12` exported by OpenSSL 3 without `-legacy` |
| `Apple didn't accept ...` | Read the `notarytool log` it printed, and fix the program, entitlement or library it names |
