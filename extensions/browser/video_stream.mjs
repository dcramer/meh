const FRAMES_PER_SECOND = 60;
const FRAME_MS = 1000 / FRAMES_PER_SECOND;
const FILMS_AT_ONCE = 2;
const STILL_AFTER_MS = 120;
const SHARPENS = 2;
const WAITS_AT_MOST_MS = 1_000;
const FULL_SIZE_AFTER_MS = 1_500;
const PLACE = "chrome://version";
const OPENS_WITHIN_MS = 10_000;
const LEVELS = [
  { from: 6_000_000, pixels: null },
  { from: 1_000_000, pixels: 1280 * 800 },
  { from: 0, pixels: 640 * 400 },
];
const ONLY_BETTER_ABOVE = 1.3;

const inStudio = (framerate) => {
  const LEAST = 100_000;
  const USUAL_LEAST = 3_000_000;
  const USUAL_MOST = 12_000_000;
  const usual = (width, height) => Math.min(USUAL_MOST, Math.max(USUAL_LEAST, Math.round(width * height * 4.5)));
  const how = (width, height, bits) => ({
    codec: "avc1.640033",
    width,
    height,
    framerate,
    bitrate: Math.max(LEAST, Math.min(usual(width, height), bits ?? Infinity)),
    latencyMode: "realtime",
    avc: { format: "annexb" },
  });
  const read = (picture) => new Blob([Uint8Array.from(atob(picture), (it) => it.charCodeAt(0))], { type: "image/jpeg" });
  const written = (chunk) => {
    const bytes = new Uint8Array(chunk.byteLength);
    chunk.copyTo(bytes);
    let text = "";
    for (let at = 0; at < bytes.length; at += 8192) text += String.fromCharCode(...bytes.subarray(at, at + 8192));
    return { video: btoa(text), whole: chunk.type === "key" };
  };

  let out = [];
  let encoder;
  let made;
  let shown;
  let line = Promise.resolve();

  globalThis.works = async () => {
    if (!globalThis.VideoEncoder) return false;
    return (await VideoEncoder.isConfigSupported(how(2560, 1600))).supported;
  };

  const even = (side) => Math.max(2, side & ~1);

  const films = async (picture, whole, pixels, bits) => {
    if (picture) {
      shown?.close();
      shown = picture;
    }
    const [fullWidth, fullHeight] = [even(shown.width), even(shown.height)];
    const scale = Math.min(1, Math.sqrt((pixels ?? Infinity) / (fullWidth * fullHeight)));
    const [width, height] = [even(fullWidth * scale), even(fullHeight * scale)];
    if (encoder?.state !== "configured") {
      encoder = new VideoEncoder({ output: (chunk) => out.push(written(chunk)), error: () => {} });
      made = undefined;
    }
    const wanted = how(width, height, bits);
    const isResized = made?.width !== width || made.height !== height;
    if (isResized || made.bitrate !== wanted.bitrate) {
      encoder.configure(wanted);
      made = wanted;
    }
    const timestamp = Math.round(performance.now() * 1000);
    const smaller =
      scale < 1 &&
      (await createImageBitmap(shown, 0, 0, fullWidth, fullHeight, { resizeWidth: width, resizeHeight: height, resizeQuality: "medium" }));
    const frame = new VideoFrame(smaller || shown, { timestamp, visibleRect: { x: 0, y: 0, width, height } });
    if (smaller) smaller.close();
    encoder.encode(frame, { keyFrame: whole || isResized });
    frame.close();
    await encoder.flush();
    return out.splice(0);
  };

  globalThis.films = (picture, ...how) => {
    const decoded = picture && createImageBitmap(read(picture));
    const filmed = Promise.all([decoded, line.catch(() => {})]).then(([its]) => films(its, ...how));
    line = filmed;
    return filmed;
  };
};

const studio = async (link) => {
  const { targetId } = await link.ask("Target.createTarget", { url: PLACE, hidden: true, background: true });
  const close = () => link.ask("Target.closeTarget", { targetId }).catch(() => {});
  try {
    const { targetInfo } = await link.ask("Target.getTargetInfo", { targetId });
    if (targetInfo.type === "page") throw new Error("this browser can't open a hidden page");
    const { sessionId } = await link.ask("Target.attachToTarget", { targetId, flatten: true });
    const expression = `location.href.startsWith("${PLACE}") && document.readyState === "complete" ? ((${inStudio})(${FRAMES_PER_SECOND}), globalThis) : undefined`;
    const by = Date.now() + OPENS_WITHIN_MS;
    let page;
    while (!page) {
      if (Date.now() > by) throw new Error("the hidden page didn't open");
      const { result } = await link.ask("Runtime.evaluate", { expression }, sessionId);
      page = result.objectId;
      if (!page) await new Promise((done) => setTimeout(done, 20));
    }
    const call = async (name, ...values) => {
      const how = {
        objectId: page,
        functionDeclaration: `function (...all) { return this.${name}(...all); }`,
        arguments: values.map((value) => ({ value })),
        awaitPromise: true,
        returnByValue: true,
      };
      const answer = await link.ask("Runtime.callFunctionOn", how, sessionId);
      if (answer.exceptionDetails) throw new Error(answer.exceptionDetails.exception?.description ?? "it can't make video");
      return answer.result.value;
    };
    return { call, close };
  } catch (error) {
    close();
    throw error;
  }
};

export const canFilm = async (link) => {
  try {
    const { call, close } = await studio(link);
    return await call("works").finally(close);
  } catch {
    return false;
  }
};

const levelOf = (bits = Infinity) => LEVELS.findIndex(({ from }) => bits >= from);

export const film = (link, { fits, shows, hasRoom, fails }) => {
  let its;
  let next;
  let size;
  let wantsWhole = true;
  let onTheWay = 0;
  let soonest = 0;
  let paced;
  let isOver = false;
  let sharpens = 0;
  let isFullSize = false;
  let still;
  let level = levelOf(fits);

  const develops = async () => {
    const most = next || wantsWhole ? FILMS_AT_ONCE : 1;
    if (!its || isOver || onTheWay >= most || !(next || size)) return;
    const now = performance.now();
    if (now < soonest) {
      paced ??= setTimeout(() => {
        paced = undefined;
        goesOn();
      }, soonest - now);
      return;
    }
    soonest = Math.max(soonest, now - FRAME_MS) + FRAME_MS;
    clearTimeout(still);
    onTheWay += 1;
    const [picture, whole] = [next, wantsWhole];
    [next, wantsWhole] = [undefined, false];
    if (picture) {
      size = { width: picture.width, height: picture.height };
      sharpens = SHARPENS;
      isFullSize = false;
      hasRoom();
    } else if (!whole) sharpens -= 1;
    const filmed = size;
    const made = await its.call("films", picture?.data ?? null, whole, isFullSize ? null : LEVELS[level].pixels, fits ?? null);
    if (isOver) return;
    for (const frame of made) shows({ ...frame, ...filmed });
    const isLeftOut = made.length === 0;
    if (isLeftOut) {
      sharpens = SHARPENS;
      wantsWhole ||= whole;
    }
    const bytes = made.reduce((sum, { video }) => sum + video.length * 0.75, 0);
    if (fits) soonest = Math.min(Math.max(soonest, now) + Math.max(0, (bytes * 8000) / fits - FRAME_MS), now + WAITS_AT_MOST_MS);
    onTheWay -= 1;
    if (next || wantsWhole) return develops();
    if (onTheWay) return;
    if (sharpens > 0) still = setTimeout(goesOn, STILL_AFTER_MS);
    else if (LEVELS[level].pixels && !isFullSize) still = setTimeout(fillsIn, FULL_SIZE_AFTER_MS);
  };

  const close = () => {
    isOver = true;
    clearTimeout(still);
    clearTimeout(paced);
    its?.close();
  };
  const goesOn = () =>
    develops().catch((error) => {
      if (isOver) return;
      close();
      fails(error);
    });

  const fillsIn = () => {
    isFullSize = true;
    sharpens = SHARPENS;
    goesOn();
  };

  studio(link).then(
    (opened) => {
      its = opened;
      if (isOver) return its.close();
      goesOn();
    },
    (error) => isOver || fails(error),
  );

  return {
    isFull: () => next !== undefined && !paced,
    takes: (picture) => {
      next = picture;
      goesOn();
    },
    fits: (bits) => {
      fits = bits;
      const best = Math.max(levelOf(bits), Math.min(level, levelOf(bits && bits / ONLY_BETTER_ABOVE)));
      const isNew = best !== level;
      if (isNew) {
        level = best;
        sharpens = SHARPENS;
      }
      if (!bits) {
        soonest = 0;
        clearTimeout(paced);
        paced = undefined;
      }
      if (isNew || next || wantsWhole) goesOn();
    },
    startsWhole: () => {
      wantsWhole = true;
      goesOn();
    },
    close,
  };
};
