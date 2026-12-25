(() => {
  const { __ask: ask, __done: done, __failed: failed } = globalThis;
  for (const name of ["__ask", "__done", "__failed"]) delete globalThis[name];
  const waiting = new Map();
  let last = 0;

  const wants = (about) => {
    last += 1;
    const asked = Promise.withResolvers();
    waiting.set(last, asked);
    ask(last, JSON.stringify(about));
    return asked.promise;
  };

  const words = (error) =>
    error instanceof Error ? `${error.message}\n${error.stack ?? ""}` : String(error);

  const calls = (run) => {
    globalThis.__call = (asked) => {
      const ran = run(JSON.parse(asked)).then(async (answer) => {
        while (waiting.size) await Promise.allSettled([...waiting.values()].map(({ promise }) => promise));
        return answer;
      });
      ran.then(
        (answer) => done(JSON.stringify(answer ?? null)),
        (error) => failed(words(error)),
      );
    };
  };

  globalThis.__answer = (id, isGood, words) => {
    const asked = waiting.get(id);
    waiting.delete(id);
    if (isGood) asked?.resolve(JSON.parse(words));
    else asked?.reject(new Error(words));
  };
  globalThis.__asks = { wants, calls };
})();
