---
name: release
description: Run a meh release from the version to the site - build, sign, verify in throwaway VMs, draft and offer it. Also nightlies, signing and notarizing Mac builds, and TestFlight. Use when asked to make, build, verify or publish a release or its installers, write a release's post or draw its image, check, fix or take back a nightly, ask which channel a build goes to, sign or notarize a Mac build, upload to TestFlight, load meh_secrets.env, or set up a Mac or GitHub for signing.
---

# Release meh

[`docs/releasing.md`](../../../docs/releasing.md) has the steps, their commands and what each computer needs. Read it first. This says
who does what, what counts as proof, and what goes wrong.

## Rules

- **Ask before each of these, every time:** pushing a tag, running Release, Verify, Notice or TestFlight,
  uploading to TestFlight. A yes to one isn't a yes to the next. Being asked for a TestFlight build is a yes to one for the team,
  and publishing a release also starts TestFlight for Beta. Say so before they publish.
- **Only the person approves signing and publishes the draft.** The Release and Notice workflows wait for them on GitHub before they get the release key.
  You're signed in to GitHub as them, so you could approve it too: never do, not with `gh api` or a browser either, and also not if they
  say yes here. Give them the link to the run. Never open, copy or try the key, and never ask for its passphrase.
- **Install release files only in VMs or on GitHub's disposable runners.** Never on a computer somebody uses, also not to check quickly. Never touch `~/.meh`,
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

Use [the release runbook](../../../docs/releasing.md#a-release). Start Release on `main` only with the person's yes.
Leave the commit and version empty unless they chose them. Never push a tag for this workflow.

- Before you start it, try the newest `main` with `mise test --clean`. It leaves the app out of the build, as GitHub does, so tests
  can fail there that pass in `mise test`.
- [Wait for the run](#while-it-runs), and ask the person to approve signing as soon as it stops for that. It only gets there once the
  inspection passed. Only they may approve it on GitHub.
- After signing, wait for **ready**. Report failures and [what wasn't tried](#what-this-cant-try).
  For a broken check, follow [the recovery steps](../../../docs/releasing.md#if-it-stops-halfway) to try the same signed files.
- Ask the person to publish, with the draft link, only once **ready** passes. The model proposes the notes or GitHub uses commit
  titles. See that they lead with [the highlights](#highlights), and check claims against the code if asked. The person can change the
  draft text and publish on GitHub. If you edit it with `gh api`, send `tag_name` along, or the draft loses its tag.
  Remind them publication starts updates and TestFlight for Beta.
- Once it's on offer, give the person [a post and its image](#highlights).
- Check Offer and the separate TestFlight run. Say whether Apple has to review the build before Beta gets it.
  A release made by hand needs the local records to offer it.
- [Build locally](../../../docs/releasing.md#when-github-cant-build-it) only with permission. Give the person the commands
  for their terminal. Only they run `draft` or sign a notice there. Keep the whole signed folder until the release is offered.

### While it runs

It needs the person twice, to approve signing and to publish the draft. Each time, they hear it from you first. They never have to
look at GitHub to find out.

- **Wait with `wait` on the run's link,** not with a loop of your own. It wakes you when the run stops for an approval and when it's
  over. It says nothing when one job fails while others go on, or when a draft is published. So give it a `deadline` of 30 minutes at
  most, look at the jobs with `gh run view <run>`, and wait again. Without `wait`, look every 20 seconds in the background, and stop at
  the status `waiting`, a failed job or the end.
- **When it needs them, `user_ask` is your first step,** with the link and what to click, before you read a log, the inspection or the
  notes. A normal reply isn't enough. Then end your turn, since they only see the question after that. What you find out later
  goes in the next message.
- **Keep waiting after you asked.** They approve or publish on GitHub, often without an answer here. Wait for the run again after the
  approval, and for Offer and TestFlight after publication.
- **Say when it's late.** Signing comes about an hour and a half after the start, and **ready** about 25 minutes after the approval.
  If a step takes longer than you told them, or a job fails, tell them then.
- Other work goes to subthreads or the background, so it never holds up a question.

### Highlights

The notes, the post and the image lead with the same two or three things.

- **Pick what would make someone try meh,** not conveniences. Look for what the last stable release didn't have at all, since titles hide
  it: 0.5.0 brought Spaces, and its proposed notes only said they're on by default.
- **Leave out what's about to change,** and what nobody has used with a real account yet. Say so if something is experimental.
- **Use plain words.** Name the thing, then say what it is. No slogans, jokes, hashtags or emoji.
- **The post** is for X, ready to paste, with at most 240 characters and this link:
  `https://github.com/dcramer/meh/releases/tag/v<version>`. They post it, never you.
- **The image** looks like [0.5.0's](example.png). Only the highlights are yours to choose. The script draws the rest and counts the
  numbers. Without arguments it lists the scenes: take one whose object fits the idea, as a house full of moons does for Spaces. Look at
  it, also 390 pixels wide, before you show it with `file_show`.

```sh
mise x -- node scripts/release-image.mjs v0.5.0 /tmp/meh-0.5.0.png 'dovecote|Spaces|One place for ongoing work' \
  'wheel|Live artifacts|Interactive pages from agents' 'clockwork|Automations|Scheduled work, experimental'
```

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

GitHub skips installation and updates on Windows and Linux on ARM. `results.json` and `mac.json` list under
`notTried` what else wasn't tried, such as `mehd` in WSL and, on GitHub's Macs, a restart. They don't mention a Windows computer without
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
`testflight team` yet is refused. Once `testflight.yml` is submitted, give the person the run link and stop: don't watch or wait for
it to finish unless asked.

Apple wants each build number of a version to be higher than the last. So make none for the team while a nightly is being made, which
the script checks. A team build ahead of a draft can also keep that release from TestFlight.

For the first time on a Mac, follow [Signing and releasing from a Mac](../../../docs/releasing.md#signing-and-releasing-from-a-mac).

| Symptom | Fix |
| --- | --- |
| `MAC_CERTIFICATE has no valid Developer ID Application certificate` | Wrong password, expired, another kind of certificate, or a `.p12` exported by OpenSSL 3 without `-legacy` |
| `Apple didn't accept ...` | Read the `notarytool log` it printed, and fix the program, entitlement or library it names |
