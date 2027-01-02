import type { Event, EventKind } from "../src/proto.ts";
import { delivered, finished, hadNothing, queued, said, started, step, you } from "./log-of.ts";

export type Exchange = { thread: string; written: Record<number, string>; said: Record<number, string>; replies: number[]; folds: number[] };

export const EXCHANGES = {
  "the cause found ten messages later stays": {
    thread: "2fb2a67",
    written: {
      9924: "Also, when I try to drag something to the sidebar and move it after overview, it doesn't actually move it. I'm dragging something from the main panel, a secondary tab, into the side panel, and it puts it as the first item and overview as the second item.",
      9928: "Also, obviously, the X in that thing I showed you above is way too far from the text.",
      9929: "Make sure you complete the task you're on, then add these to the list to fix.",
    },
    said: {
      9933: "I'm finishing the cards, then fixing three tab issues: the × that vanishes, the × sitting too far from its text, and a dropped tab landing before Overview. I've also stopped the disk-wide search.",
      9946: "The toolkit's tooltip doesn't take the pointer by itself, so my first guess may be wrong. I'll read how the × is built while the app compiles.",
      9965: "The build log hasn't moved in a few minutes, so I'm checking that the build is still alive.",
      9972: "The × button was pushing the pointer off its tab, which dropped the hover highlight and the × with it, so the tooltip is not the cause. I'm preparing the tab fixes in the other worktree while the app compiles, with the cards landing first.",
      9979: "The tab itself already keeps the pointer from the title bar, so the × doesn't have to. Next I need the third place that builds tabs, and the code that draws the drop slot.",
      9996: "The pointer coordinates already account for zoom, so the tooltip can go exactly below the row. I'll write the × fixes now, and try the drag in the real app once it's up.",
      10005: "The app is built. Now the cards: an agent message with a table, a drawing and a page, then a long answer.",
      10017: "The cards look right in the real app. Next, a long answer, the light theme, and the drag you described.",
      10034: "The card is good, and its tab opens right. I noticed one mismatch: the card says \"Page\" with a globe, while its tab and Overview say \"Drawing\" with a picture icon. I'll fix that too. Now the drag.",
      10041: "Dropping just past where Overview was lands before it, since the placeholder has already pushed Overview to the right. I'll check whether going further right works at all.",
      10048: "The placeholder shifts Overview aside before the app measures it, so a drop just past Overview's original spot still registers as before it. I'll measure the tabs as if the placeholder weren't there, and then check how kinds are named across the app.",
      10057: "The page lacks three of the app's icons (`image`, `table` and `file-text`), so its cards used stand-ins. I'll add them and use the app's icon for each kind.",
      10062: "I'll draw the missing icons and test the cards now. At the same time I'll write the drag fix, so one build and one full test run cover everything.",
      10069: "27 card and diagram tests pass. Now the measuring: a tab dragged in from elsewhere counts neighbours where they'd be without the placeholder, and only in the row it's drawn in.",
      10074: "I'll add a test that drags with the real pointer and drops just past where Overview was.",
      10079: "Now I'll put everything on one branch: the cards, then the tab fixes. Then I build it and run the new tests in the worktree with the warm cache.",
      10093: "Code is outlined now, like the cards. The icon check runs slowly on this busy computer, so I'm waiting for it.",
      10103: "While it compiles, I'll tidy the commits without touching the files, and check in on dibs.",
      10110: "No overlap there. Back to the tab tests.",
      10115: "I'll let this wait run in the background, so I'm told as soon as it's done.",
      10123: "My changes read right to me. Waiting for the test result.",
    },
    replies: [9933, 9972, 10048],
    folds: [9996, 10005, 10017, 10057, 10062, 10079, 10093, 10103, 10110, 10115],
  },
  "the result of something handed off stays, 14 messages later": {
    thread: "b9c2a0d",
    written: {
      1270: "You might want to spin up a thread to look into that shared build cache. I don't know what's going on",
    },
    said: {
      1278: "Good idea. I'll give it to a subthread of its own, with what we know so far, and carry on with artifacts here.",
      1289: "Pinning already goes through the shared path, but rename, archive, restore, move and delete are sent by hand from about a dozen places. I'm running two read-only searches for that pattern while I settle on a design.",
      1326: "Eight desktop senders and six phone senders each have their own \"Not connected\" text, success toast and undo. Before designing this, I need to check how the gateway handles a device that's off, how queued changes are stored and retried, and how threads show success and Undo.",
      1385: "The design is taking shape, and a lint already blocks `link.set(…)` outside the shared path. I'm reading that lint, the queue, and the second shared path, `Act`, next.",
      1426: "The design points to a guard covering more than artifacts, since the lint only checks `link.set` while the fourteen came through `link.tell`. I'm counting who uses `link.tell` and checking how deleting and repeating behave.",
      1525: "Pins already go through the shared path, but twelve separate places still send the other artifact changes by hand. I'll read the shared path once more, then build on it.",
      1599: "The shape is settled. I'm writing the shared artifact change first, with its words, its Undo and its tests.",
      1787: "Both code searches returned about 28 matches, and I'll check the worst myself next. The shared artifact path now compiles, and I'm fixing two tests that generated a new ID on every call before switching the desktop app over.",
      1816: "All three apps now send artifact changes the same way, and the old senders are gone. Next, a lint will refuse any new ones. I'm turning it on now to see what else in the code sends changes directly.",
      1825: "The lint works: it has found 12 direct sends in the shared client already. I'm going through each one to see whether it's legitimate.",
      1852: "I'm wrapping up the lint and adding a phone test that archives an artifact, undoes it, and has a delete refused. Then I'll run the tests around the change, with Android building alongside.",
      1857: "Useful catch: this test failed because of a fault that's already there. The phone's \"Undo\" tap looks like it never gets through at all, so I'm checking that.",
      1862: "The `id` field in each request clashes with an identical field name inside it, which is why \"Undo\" never arrives on either phone and untick-a-skill fails too. I'm confirming that and then removing the clash.",
      1867: "Three things on both phones are confirmed broken: Undo on a notice, unticking a skill in a permission request, and reading a requested skill. I'm fixing the cause in a separate commit underneath this one.",
      1889: "The build cache is fixed: a subthread found the cause and the fix is on `main`, so `mise test` should work again here. I'm rebasing this branch onto it, then running the Rust lint and desktop tests for the artifact work.",
      1895: "Lint and all 1,702 tests pass on top of the cache fix. Next I'm giving the artifact commit its real message and fixing the missing audit line for deletes.",
      1926: "Your activity log never said who deleted an artifact or ran an automation by hand. I'm fixing that now, with one compile error left to clear. After that comes the independent review.",
      1938: "Our own architecture rule refused that second log line, rightly. I'll write it the allowed way and commit again.",
    },
    replies: [1278, 1889],
    folds: [1426, 1816, 1857, 1862, 1867],
  },
  "an answer in the fourth message stays": {
    thread: "2fb2a67",
    written: {
      800: "Get some images in there for co-pilot and stuff too. And then we also probably want a skill that defines how we make images like the perimeters or something that's really simple since I'm assuming we can't do this with code that way when we add new first-party extensions or third-party ones could provide this level of icon.",
      801: "Though we might also not want to change third-party stuff. I'm not sure. That might be a problem. Do you see any issues there?",
    },
    said: {
      807: "You're asking the right question about third-party logos, and I'll check it properly: first how the app takes in an extension's icon today, and what it lets one contain.",
      814: "Useful: the app refuses masks in uploaded SVGs, and my engraving uses one. A clip path does the same job. I'll switch to that and check what an extension's `icon.svg` may contain.",
      833: "The wide Overview and tinted box both work; next I'm adding the pickers so Copilot and Codex appear in the UI, then the skill, after checking the icon rules and script checks.",
      840: "Third-party extensions pick their icons by name from our list, so they switch to the new set automatically, leaving only their own `icon.svg` to decide. Next I'm building a small script to convert a plain SVG into one of our icons.",
      848: "That's my bug: a path's `Z` takes no numbers, so its loop never moves on. I'll stop that run and fix it.",
      854: "The arc flags need reading one by one rather than with one expression. Fixing that properly.",
      861: "Two real bugs: lines after a move were read as relative, and filled logos lost their own fill rule, which put rings in Copilot's eyes. Filled shapes should pass through exactly as given.",
      868: "Now the skill text, and support for logos made of several paths. After that I'll finish the mock's pickers.",
      881: "It all reads as one set now. I'll load the checking tools, then go through every state and scan for any old icon left in the UI.",
    },
    replies: [807, 833, 840],
    folds: [848, 854, 861],
  },
  "a reply after an unrelated note stays": {
    thread: "8d017d3",
    written: {
      508: "We're going to support third-party extensions, but there are none yet, and even if there were, they could just update them. We don't need the docs or whatever that you were trying to do.",
    },
    said: {
      509: "Only one pattern occurred twice. I'll fix that and update the other tests in the same pass.",
      515: "Understood. I won't write any migration docs, only delete the section about the old format, since it would now be wrong. Next I'll type-check everything and see whether the engine build finished.",
      523: "The engine is rebuilt, and only a few leftovers don't compile. I'll fix those, then correct the two docs lines and write the rule in `AGENTS.md`.",
      554: "The leftover compile errors are fixed and a final type-check is running. I'm now rereading the riskiest parts, beginning with the provider sign-in stripping for older devices.",
      563: "Stripping is the right call, since the gateway already removes sign-in for devices that know the extension's `api`, so the lowered manifest matches. The type-check is still running, and I'll run the tests once it releases the build folder.",
    },
    replies: [515],
    folds: [],
  },
  "each of two messages keeps its own reply": {
    thread: "2fb2a67",
    written: {
      5436: "This thing also sucks, let alone that these just take you to settings. It's kind of silly.",
      5439: "I also opened up dibs, which is an extension in the side panel and I can't drag the tab to the main panel.",
    },
    said: {
      5440: "The top row's label isn't working, since the device name is cut off and both parts just lead to settings. I'm redoing that row with Overview in the same mock, built from the real app.",
      5448: "I missed dragging tabs to the main pane, which the approved design included, so I'll build that with the new top row. First I'm finishing the Overview mock and the top row.",
      5455: "The mock's script isn't running: one of its names clashes with the browser's own. I'm fixing that.",
      5483: "Lint is clean. I'm committing the icons and moving them onto the newest `main`, so the review and the iPhone check can start.",
    },
    replies: [5440, 5448],
    folds: [],
  },
} satisfies Record<string, Exchange>;

export const ISLANDS = EXCHANGES["the cause found ten messages later stays"];
export const WOKEN_NOTE = "All 59 pass, including the two new drag tests. I'll commit the fixes separately, and rebuild the app to see them live.";
export const WOKEN_LAST_WORDS = "The commits are in and the app is rebuilding. I'll go on when it's up.";

const work = (seq: string | number) => step(`s${seq}`, "run", "mise test");

export function steeredTurn({ written, said: messages }: Exchange, isSteered = true): EventKind[] {
  const all = Object.entries(messages);
  const writes = Object.entries(written).map(([seq, text]) => queued(`u${seq}`, text));
  return [
    you("ask", "Go on."), started, said("before", "The third part is still running."), work("before"),
    ...(isSteered ? [...writes, delivered(...Object.keys(written).map((seq) => `u${seq}`))] : []),
    ...all.flatMap(([seq, text], i) => [said(`m${seq}`, text), ...(i < all.length - 1 ? [work(seq)] : [])]),
    finished,
  ];
}

const wokenTurn: EventKind[] = [started, said("woken note", WOKEN_NOTE), work("woken"), said("woken last words", WOKEN_LAST_WORDS), hadNothing];

const SECOND = 1000;
export function islandsThread(): Event[] {
  const first = steeredTurn(ISLANDS);
  const wokenAt = first.length * SECOND;
  return [
    ...first.map((kind, i): Event => ({ seq: i + 1, at_ms: i * SECOND, ...kind })),
    ...wokenTurn.map((kind, i): Event => ({ seq: first.length + i + 1, at_ms: wokenAt + (i * 18 * SECOND) / (wokenTurn.length - 1), ...kind })),
  ];
}
