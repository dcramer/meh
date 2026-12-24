import { spawn } from "node:child_process";

const FRAME_IS_OVER_AFTER_MS = 20;
const WHOLE_WITHIN_MS = 5_000;
const AGAIN_AFTER_MS = 500;
const MOST_PATIENCE_MS = 60_000;
const ONLY_BETTER_ABOVE = 1.3;
const LEVELS = [
  { from: 2_000_000, scale: 1.5, bits: 2_000_000 },
  { from: 1_000_000, scale: 1, bits: 1_000_000 },
  { from: 0, scale: 0.75, bits: 500_000 },
];

const START_CODE = Buffer.from([0, 0, 0, 1]);
const splitNals = () => {
  let waiting = Buffer.alloc(0);
  return {
    goesOnFrom: (more) => waiting.length > 0 || more.indexOf(START_CODE) === 0,
    more: (more) => {
      waiting = Buffer.concat([waiting, more]);
      const out = [];
      for (;;) {
        const next = waiting.indexOf(START_CODE, START_CODE.length);
        if (next < 0) return out;
        out.push(waiting.subarray(0, next));
        waiting = waiting.subarray(next);
      }
    },
    rest: () => {
      const last = waiting;
      waiting = Buffer.alloc(0);
      return last;
    },
  };
};

const even = (n) => Math.max(16, Math.floor(n / 2) * 2);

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

export const films = ({ adb, serial, width, height }, { fits, shows }) => {
  const opens = ({ scale, bits }, { shows, ended }) => {
    const size = `${even(width * scale)}x${even(height * scale)}`;
    const how = ["--output-format=h264", "--size", size, "--bit-rate", `${bits}`, "-"];
    const its = spawn(adb, ["-s", serial, "exec-out", "screenrecord", ...how], { stdio: ["ignore", "pipe", "ignore"] });
    const nals = splitNals();
    let isStopped = false;
    let over;
    let sps;
    let pps;
    const takes = (nal) => {
      const kind = nal[4] & 31;
      if (kind === 7) sps = nal;
      else if (kind === 8) pps = nal;
      else if (kind === 5) shows(true, sps && pps ? Buffer.concat([sps, pps, nal]) : nal);
      else if (kind === 1) shows(false, nal);
    };
    const stop = () => {
      isStopped = true;
      clearTimeout(over);
      its.kill();
    };
    its.stdout.on("data", (more) => {
      clearTimeout(over);
      if (isStopped) return;
      if (!nals.goesOnFrom(more)) {
        stop();
        return ended(0);
      }
      nals.more(more).forEach(takes);
      over = setTimeout(() => takes(nals.rest()), FRAME_IS_OVER_AFTER_MS);
    });
    its.once("exit", () => ended()).once("error", () => ended());
    return stop;
  };
  return follows(LEVELS, opens, fits, shows);
};
