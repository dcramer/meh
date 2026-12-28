import { asks, double, fieldsOf, message, whole } from "./idb.mjs";

const TURNS_WITHIN_MS = 300;
const WHOLE_WITHIN_MS = 5_000;
const AGAIN_AFTER_MS = 1_000;
const MOST_PATIENCE_MS = 60_000;
const ONLY_BETTER_ABOVE = 1.3;

const SIZE_OF_JPEG = Buffer.from([0xff, 0xc0]);
export const isWidePicture = (picture) => {
  const size = picture.indexOf(SIZE_OF_JPEG);
  return size < 0 ? undefined : picture.readUInt16BE(size + 7) > picture.readUInt16BE(size + 5);
};

const END_OF_JPEG = Buffer.from([0xff, 0xd9]);
const START_OF_JPEG = Buffer.from([0xff, 0xd8, 0xff]);
const pictures = () => {
  let waiting = Buffer.alloc(0);
  return (more) => {
    const all = [];
    waiting = Buffer.concat([waiting, more]);
    for (;;) {
      const start = waiting.indexOf(START_OF_JPEG);
      const end = start < 0 ? -1 : waiting.indexOf(END_OF_JPEG, start);
      if (end < 0) return all;
      all.push(waiting.subarray(start, end + 2));
      waiting = waiting.subarray(end + 2);
    }
  };
};

const START_CODE = Buffer.from([0, 0, 0, 1]);
const SEQUENCE = 7;
const HIGH = 100;
const isWideIn = (sequence) => {
  const its = sequence.filter((byte, at) => byte !== 3 || at < 2 || sequence[at - 1] || sequence[at - 2]);
  let at = 8 * 4;
  const bit = () => ((its[at >> 3] ?? 255) >> (7 - (at++ & 7))) & 1;
  const number = () => {
    let zeros = 0;
    while (!bit()) zeros += 1;
    let value = 1;
    for (; zeros > 0; zeros -= 1) value = value * 2 + bit();
    return value - 1;
  };
  const skips = (count) => Array.from({ length: count }, number);
  skips(1);
  if (its[1] >= HIGH) {
    skips(3);
    at += 2;
  }
  skips(1);
  if (number() === 0) skips(1);
  skips(1);
  at += 1;
  return number() > number();
};
export const isWideFilm = (more) => {
  const isWhole = more.indexOf(START_CODE) === 0 && (more[4] & 31) === SEQUENCE;
  return isWhole ? isWideIn(more.subarray(4, more.indexOf(START_CODE, 4))) : undefined;
};

const filmed = (scale, bits) => message(1, double(5, scale), ...(bits ? [double(6, bits)] : []));
const KINDS = {
  pictures: {
    levels: [{ from: 0, asked: message(1, whole(3, 2), double(4, 0.7), double(5, 0.5)) }],
    reads: pictures,
    isWideIn: isWidePicture,
    isWhole: () => true,
  },
  video: {
    levels: [
      { from: 5_500_000, asked: filmed(0.66) },
      { from: 2_000_000, asked: filmed(0.66, 2_000_000) },
      { from: 1_000_000, asked: filmed(0.66, 1_000_000) },
      { from: 0, asked: filmed(0.33, 500_000) },
    ],
    reads: () => (more) => [more],
    isWideIn: isWideFilm,
    isWhole: (frame) => isWideFilm(frame) !== undefined,
  },
};

const follows = (levels, opens, fits, shows) => {
  const levelOf = (bits = Infinity) => levels.findIndex(({ from }) => bits >= from);
  let level = levelOf(fits);
  let now;
  let next;
  let wantsWhole = false;
  let patience = WHOLE_WITHIN_MS;
  let late;
  let later;

  const ends = (one) => one?.stop();
  const starts = () => {
    clearTimeout(late);
    clearTimeout(later);
    ends(next);
    const its = { level };
    next = its;
    late = setTimeout(() => {
      next = undefined;
      ends(its);
      patience = Math.min(patience * 2, MOST_PATIENCE_MS);
      if (!now || wantsWhole) starts();
    }, patience);
    its.stop = opens(levels[level], {
      shows: (isWhole, ...frame) => {
        if (its === next && isWhole) {
          clearTimeout(late);
          patience = WHOLE_WITHIN_MS;
          ends(now);
          [now, next] = [its, undefined];
          wantsWhole = false;
        }
        if (its === now) shows(isWhole, ...frame);
      },
      ended: (after = AGAIN_AFTER_MS) => {
        if (its === next) {
          clearTimeout(late);
          next = undefined;
        } else if (its === now) now = undefined;
        else return;
        clearTimeout(later);
        later = setTimeout(() => (!now || wantsWhole) && starts(), after);
      },
    });
  };
  starts();

  return {
    fits: (bits) => {
      level = Math.max(levelOf(bits), Math.min(level, levelOf(bits && bits / ONLY_BETTER_ABOVE)));
      if (!now && !next) return;
      if ((next ?? now).level === level) return;
      if (now?.level !== level || wantsWhole) return starts();
      clearTimeout(late);
      const unwanted = next;
      next = undefined;
      ends(unwanted);
    },
    startsWhole: () => {
      if (!now) return;
      wantsWhole = true;
      if (!next) starts();
    },
    stop: () => {
      clearTimeout(late);
      clearTimeout(later);
      const all = [now, next];
      [now, next] = [];
      all.forEach(ends);
    },
  };
};

export const films = (link, kind, { fits, isWide, shows }) => {
  const { levels, reads, isWideIn, isWhole } = KINDS[kind];
  const opens = ({ asked }, { shows, ended }) => {
    const framesIn = reads();
    let uprightFirst = isWide() ? [] : undefined;
    let isStopped = false;
    const begins = (...all) => {
      uprightFirst = undefined;
      all.forEach((frame) => shows(isWhole(frame), frame));
    };
    const takes = (frame) => {
      if (!uprightFirst || isWideIn(frame)) return begins(frame);
      if (uprightFirst.push(frame) === 1) setTimeout(() => uprightFirst && !isStopped && begins(...uprightFirst), TURNS_WITHIN_MS);
    };
    const stream = asks(link, "video_stream", (told) => {
      const { 2: payload } = fieldsOf(told);
      const { 2: more } = payload ? fieldsOf(payload) : {};
      if (more && !isStopped) framesIn(more).forEach(takes);
    });
    stream.send(asked);
    stream.answer.then(() => ended(), () => ended());
    return () => {
      isStopped = true;
      stream.send(message(2));
      stream.end();
    };
  };
  return follows(levels, opens, fits, shows);
};
