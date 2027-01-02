import type { Call, Finding, Matches, Tell } from "./proto.ts";
import { rangesOf, folded } from "./text-ranges.ts";

const TYPING_RESTS_MS = 120;
const SAYS_SEARCHING_AFTER_MS = 400;
const NEWS_RESTS_MS = 1000;
const PAINTS_EVERY_MS = 100;
const CLEAR_PX = 24;
const SIDE_PX = 16;

type Pick = "near" | "first" | "last";
type Move = { index: number; pick: number | Pick; older: boolean };
type Found = Extract<Tell, { tell: "matches" }>;

export interface Landed {
  parts(): { node: Element; skips?: string }[];
  showWhole(): void;
  isAway: boolean;
}

interface Around {
  readonly box: HTMLElement;
  readonly log: HTMLElement;
  lastSeen(): number;
  land(seq: number, then: (landed: Landed | null) => void): void;
  leave(): void;
  openAround(node: Element): void;
  goTo(node: Element, offset: number): void;
  room(): { top: number; bottom: number };
  ask(call: Extract<Call, { call: "needMatches" }>): void;
  shows(finding: Finding): void;
}

const highlight = (name: string, ranges: Range[], priority = 0) => {
  if (!ranges.length) return void CSS.highlights?.delete(name);
  const all = new Highlight();
  for (const range of ranges) all.add(range);
  all.priority = priority;
  CSS.highlights?.set(name, all);
};

export class Find {
  #around: Around;
  #isOpen = false;
  #words = "";
  #matches: Matches[] = [];
  #through = 0;
  #isCut = false;
  #note: string | null = null;
  #asked: { words: string; after: number } | null = null;
  #isWaiting = false;
  #saysSearching = false;
  #at: { seq: number; nth: number } | null = null;
  #landed: Landed | null = null;
  #round = 0;
  #next: Move | null = null;
  #isMoving = false;
  #typing: ReturnType<typeof setTimeout> | undefined;
  #patience: ReturnType<typeof setTimeout> | undefined;
  #hearing: ReturnType<typeof setTimeout> | undefined;
  #painting: ReturnType<typeof setTimeout> | undefined;
  #needsAll = false;
  #moves = false;
  #origin = Infinity;
  #said = "";
  #changes = new MutationObserver(() => this.#paintsSoon());

  constructor(around: Around) {
    this.#around = around;
  }

  get isOpen(): boolean {
    return this.#isOpen;
  }

  open() {
    if (this.#isOpen) return;
    this.#isOpen = true;
    this.#changes.observe(this.#around.log, { childList: true, characterData: true, subtree: true, attributes: true, attributeFilter: ["hidden"] });
    this.#says();
  }

  close() {
    if (!this.#isOpen) return;
    this.#isOpen = false;
    this.#changes.disconnect();
    this.#forget();
    this.#words = "";
    this.#says();
  }

  type(words: string) {
    this.open();
    if (folded(words) === folded(this.#words)) return;
    clearTimeout(this.#typing);
    this.#words = words;
    this.#typing = setTimeout(() => this.#search(), folded(words) ? TYPING_RESTS_MS : 0);
  }

  step(older: boolean) {
    if (!this.#isOpen || !folded(this.#words)) return;
    if (this.#asked?.words !== this.#words) {
      clearTimeout(this.#typing);
      return this.#search();
    }
    if (this.#isWaiting && !this.#matches.length) return;
    const index = this.#index;
    if (index < 0) return this.#start();
    const nth = this.#at!.nth + (older ? -1 : 1);
    if (nth >= 0 && nth < this.#matches[index]!.count) return this.#go(index, nth, older);
    this.#go(this.#wrap(index + (older ? -1 : 1)), older ? "last" : "first", older);
  }

  take({ words, after, matches, through, isCut, note }: Found) {
    if (!this.#isOpen || words !== this.#asked?.words || after !== this.#asked.after) return;
    clearTimeout(this.#patience);
    this.#isWaiting = this.#saysSearching = false;
    const isFirst = !after;
    if (isFirst) this.#matches = matches.map((match) => ({ ...match }));
    else {
      const known = new Set(this.#matches.map(({ seq }) => seq));
      this.#matches.push(...matches.filter(({ seq }) => !known.has(seq)));
    }
    this.#through = Math.max(through, isFirst ? 0 : this.#through);
    this.#isCut = isFirst ? isCut : this.#isCut || isCut;
    this.#note = note;
    if (this.#moves) return this.#start();
    const match = this.#matches[this.#index];
    if (match) match.count = Math.max(match.count, this.#at!.nth + 1);
    else this.#at = this.#landed = null;
    this.#says();
    this.#paintsSoon();
  }

  news(newest: number, changesOld: boolean) {
    if (!this.#isOpen || !folded(this.#words) || newest <= this.#through) return;
    this.#needsAll ||= changesOld || this.#note !== null;
    this.#hearing ??= setTimeout(() => {
      this.#hearing = undefined;
      if (this.#isWaiting) return this.news(newest, false);
      this.#asks(this.#needsAll ? 0 : this.#through);
    }, NEWS_RESTS_MS);
  }

  yieldTo(seq: number) {
    if (!this.#isOpen) return;
    this.#round++;
    this.#around.leave();
    this.#moves = false;
    this.#origin = seq;
    this.#at = this.#landed = null;
    this.#says();
    this.#paintsSoon();
  }

  again() {
    if (!this.#isOpen || !folded(this.#words)) return;
    this.#moves = !this.#landed;
    this.#asks(0);
  }

  get #index(): number {
    return this.#at ? this.#matches.findIndex(({ seq }) => seq === this.#at!.seq) : -1;
  }

  #wrap(index: number): number {
    const all = this.#matches.length;
    return (index + all) % all;
  }

  #forget() {
    for (const timer of [this.#typing, this.#patience, this.#hearing, this.#painting]) clearTimeout(timer);
    this.#hearing = this.#painting = undefined;
    this.#round++;
    this.#around.leave();
    this.#matches = [];
    [this.#asked, this.#at, this.#landed, this.#note] = [null, null, null, null];
    this.#through = 0;
    this.#isCut = this.#isWaiting = this.#saysSearching = this.#needsAll = this.#moves = false;
    highlight("match", []);
    highlight("current-match", []);
  }

  #search() {
    if (!folded(this.#words)) {
      this.#forget();
      return this.#says();
    }
    if (!this.#moves) this.#origin = this.#at?.seq ?? this.#around.lastSeen();
    this.#round++;
    this.#around.leave();
    this.#matches = [];
    this.#at = this.#landed = this.#note = null;
    this.#isCut = this.#saysSearching = false;
    this.#moves = true;
    this.#asks(0);
    this.#says();
    this.#paint();
  }

  #asks(after: number) {
    this.#needsAll = false;
    this.#asked = { words: this.#words, after };
    this.#isWaiting = true;
    clearTimeout(this.#patience);
    if (!after) {
      this.#patience = setTimeout(() => {
        this.#saysSearching = true;
        this.#says();
      }, SAYS_SEARCHING_AFTER_MS);
    }
    this.#around.ask({ call: "needMatches", words: this.#words, after });
  }

  #start() {
    this.#moves = false;
    if (!this.#matches.length) {
      this.#at = this.#landed = null;
      this.#says();
      return this.#paintsSoon();
    }
    const near = this.#matches.findLastIndex(({ seq }) => seq <= this.#origin);
    this.#go(Math.max(near, 0), "near", near >= 0);
  }

  #go(index: number, pick: number | Pick, older: boolean) {
    this.#next = { index, pick, older };
    if (this.#isMoving) return;
    this.#isMoving = true;
    try {
      for (let move = this.#next as Move | null; move; move = this.#next) {
        this.#next = null;
        this.#moveTo(move);
      }
    } finally {
      this.#isMoving = false;
    }
  }

  #moveTo({ index, pick, older }: Move) {
    const match = this.#matches[index]!;
    const expected = typeof pick === "number" ? pick : pick === "first" ? 0 : match.count - 1;
    this.#at = { seq: match.seq, nth: expected };
    this.#landed = null;
    this.#says();
    const round = ++this.#round;
    this.#around.land(match.seq, (landed) => {
      if (round !== this.#round) return;
      const all = landed ? this.#rangesIn(landed, match.count) : [];
      if (!landed || (!all.length && !landed.isAway)) return this.#drop(match, older);
      if (all.length) match.count = all.length;
      const nth = pick === "near" ? this.#nearest(all) : pick === "first" ? 0 : pick === "last" ? all.length - 1 : pick;
      this.#at = { seq: match.seq, nth: Math.max(0, Math.min(nth, match.count - 1)) };
      this.#landed = landed;
      const range = all[this.#at.nth];
      if (range) {
        this.#around.openAround(range.startContainer.parentElement!);
        this.#bring(range);
      } else this.#bring(landed.parts()[0]?.node ?? null);
      this.#paint();
      this.#says();
    });
  }

  #rangesIn(landed: Landed, expected: number): Range[] {
    const look = () => landed.parts().flatMap(({ node, skips }) => rangesOf(node, this.#words, skips));
    const all = look();
    if (all.length >= expected) return all;
    landed.showWhole();
    return look();
  }

  #drop(match: Matches, older: boolean) {
    const index = this.#matches.indexOf(match);
    if (index < 0) return;
    this.#matches.splice(index, 1);
    if (!this.#matches.length) return this.#start();
    this.#go(this.#wrap(older ? index - 1 : index), older ? "last" : "first", older);
  }

  #nearest(ranges: Range[]): number {
    const { bottom } = this.#around.room();
    return Math.max(0, ranges.findLastIndex((range) => range.getBoundingClientRect().top < bottom));
  }

  #bring(what: Range | Element | null) {
    if (!what) return;
    const { box } = this.#around;
    const node = what instanceof Range ? what.startContainer.parentElement! : what;
    for (let at: HTMLElement | null = node as HTMLElement; at && at !== box; at = at.parentElement) {
      const isWide = at.scrollWidth > at.clientWidth;
      const isTall = at.scrollHeight > at.clientHeight;
      if ((!isWide && !isTall) || !/auto|scroll/.test(getComputedStyle(at).overflow)) continue;
      const its = at.getBoundingClientRect();
      const { left, right, top, bottom } = what.getBoundingClientRect();
      if (isWide && (left < its.left + SIDE_PX || right > its.right - SIDE_PX)) at.scrollLeft += left - its.left - its.width / 3;
      if (isTall && (top < its.top || bottom > its.bottom)) at.scrollTop += top - its.top - its.height / 3;
    }
    const { top: start } = box.getBoundingClientRect();
    const room = this.#around.room();
    const { top, bottom } = what.getBoundingClientRect();
    const isSeen = top >= room.top + CLEAR_PX && bottom <= room.bottom - CLEAR_PX;
    const wanted = isSeen ? top : room.top + Math.max(CLEAR_PX, (room.bottom - room.top) / 3);
    this.#around.goTo(node, wanted - start + node.getBoundingClientRect().top - top);
  }

  #paintsSoon() {
    this.#painting ??= setTimeout(() => this.#paint(), PAINTS_EVERY_MS);
  }

  #paint() {
    clearTimeout(this.#painting);
    this.#painting = undefined;
    if (!this.#isOpen) return;
    highlight("match", rangesOf(this.#around.log, this.#words));
    const here = this.#landed?.parts().flatMap(({ node, skips }) => rangesOf(node, this.#words, skips))[this.#at!.nth];
    highlight("current-match", here ? [here] : [], 1);
  }

  get #sentence(): string {
    if (!folded(this.#words)) return "";
    const index = this.#index;
    if (index >= 0) {
      return `${this.#total(index) + this.#at!.nth + 1} of ${this.#total()}${this.#isCut ? "+" : ""}`;
    }
    if (this.#isWaiting) return this.#saysSearching ? "Searching…" : "";
    const all = this.#total();
    if (all) return `${all}${this.#isCut ? "+" : ""} ${all === 1 ? "match" : "matches"}`;
    return this.#asked ? "No matches" : "";
  }

  #total(until = this.#matches.length): number {
    return this.#matches.slice(0, until).reduce((sum, { count }) => sum + count, 0);
  }

  #says() {
    const finding: Finding = { words: this.#words, says: this.#sentence, can_step: this.#matches.length > 0, note: this.#note };
    const now = JSON.stringify(finding);
    if (now === this.#said) return;
    this.#said = now;
    this.#around.shows(finding);
  }
}
