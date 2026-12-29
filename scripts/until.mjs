export const IS_STUCK_MS = 60_000;
const BETWEEN_LOOKS_MS = 10;
const STUCK = Symbol('stuck');
const realSetTimeout = globalThis.setTimeout;
const realClearTimeout = globalThis.clearTimeout;

export async function until(look, { is = Boolean, goesOn = () => true, last = () => undefined, isStuck = IS_STUCK_MS } = {}) {
  let seen;
  let timer;
  const stuck = new Promise((done) => (timer = realSetTimeout(() => done(STUCK), isStuck)));
  const orStuck = async (what) => {
    const came = await Promise.race([what, stuck]);
    if (came === STUCK) throw gaveUp('never came');
    return came;
  };
  const gaveUp = (why) => new Error(`${look} ${why}. Last: ${JSON.stringify(last() ?? seen)?.slice(0, 2000)}`);
  try {
    for (;;) {
      seen = await orStuck(look());
      if (is(seen)) return seen;
      if (!goesOn()) throw gaveUp('ended before it came');
      await orStuck(new Promise((done) => realSetTimeout(done, BETWEEN_LOOKS_MS)));
    }
  } finally {
    realClearTimeout(timer);
  }
}
