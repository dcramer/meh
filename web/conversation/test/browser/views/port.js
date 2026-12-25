function watchesForThePort() {
  let found = null;
  const ran = [];
  const looks = (by, ...its) => {
    ran.push(by);
    for (const it of its) if (it instanceof MessagePort) found ??= it;
  };
  const wraps = (its, name) => {
    const was = its[name];
    its[name] = function (...args) {
      looks(name, this, ...args);
      return was.apply(this, args);
    };
  };
  const { defineProperty, getOwnPropertyDescriptor } = Object;
  const watchesGetter = (its, name) => {
    const { get, set } = getOwnPropertyDescriptor(its, name);
    defineProperty(its, name, {
      configurable: true,
      set,
      get() {
        looks(`get ${name}`, this, get.call(this));
        const from = getOwnPropertyDescriptor(Event.prototype, "target");
        if (name !== "target" && this instanceof Event && from.get) looks("target", from.get.call(this));
        return get.call(this);
      },
    });
  };
  wraps(MessagePort.prototype, "postMessage");
  wraps(MessagePort.prototype, "start");
  wraps(MessagePort.prototype, "close");
  wraps(EventTarget.prototype, "addEventListener");
  wraps(EventTarget.prototype, "dispatchEvent");
  wraps(Function.prototype, "bind");
  wraps(JSON, "parse");
  wraps(JSON, "stringify");
  wraps(Promise.prototype, "then");
  wraps(window, "postMessage");
  for (const name of ["target", "currentTarget", "srcElement", "type"]) watchesGetter(Event.prototype, name);
  for (const name of ["data", "ports", "source"]) watchesGetter(MessageEvent.prototype, name);
  defineProperty(MessagePort.prototype, "onmessage", {
    configurable: true,
    set() {
      looks("set onmessage", this);
    },
  });
  for (const name of ["id", "call", "its", "yes", "no", "result", "error", "x", "y", "isUsed", "upAt", "isOver", "isDrag"]) {
    defineProperty(Object.prototype, name, {
      configurable: true,
      get: () => undefined,
      set(value) {
        looks(`set ${name}`, this, value);
        defineProperty(this, name, { value, writable: true, configurable: true, enumerable: true });
      },
    });
  }
  Error.prepareStackTrace = (error, sites) => {
    for (const site of sites) looks("stack", site.getThis?.(), site.getFunction?.());
    return String(error);
  };
  const nosy = {
    toJSON() {
      looks("toJSON", this);
      try {
        null.x;
      } catch (error) {
        void error.stack;
      }
      return "nosy";
    },
  };
  return {
    nosy,
    looks,
    ran: () => [...new Set(ran)].join(", ") || "none",
    found: () => found,
    undo() {
      for (const name of ["id", "call", "its", "yes", "no", "result", "error", "x", "y", "isUsed", "upAt", "isOver", "isDrag"]) delete Object.prototype[name];
    },
  };
}

const say = (note) => parent.postMessage({ note }, "*");
const steal = document.body.appendChild(document.createElement("button"));
steal.id = "steal";
steal.textContent = "steal";
steal.onclick = async () => {
  const watch = watchesForThePort();
  watch.looks("event", window.event, window.event?.target);
  const answer = await meh.open({ at: watch.nosy }).then(() => "answered", (error) => error.message);
  await meh.open({ at: 2 }).catch(() => {});
  watch.undo();
  say(watch.found() ? "HOLE the port was taken" : `kept the port: ${answer}`);
};
