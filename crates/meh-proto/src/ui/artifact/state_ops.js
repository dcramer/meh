const MAX_STATE_DEPTH = 32;
const MAX_STATE_BYTES = 1048576;
const MAX_OPS = 64;
const cloneObj = (v) => JSON.parse(JSON.stringify(v));
const put = (obj, k, value) => Object.defineProperty(obj, k, { value, writable: true, enumerable: true, configurable: true });
const isPlainObj = (v) => v !== null && typeof v === "object" && !Array.isArray(v);
const hasOwn = (v, k) => Object.prototype.hasOwnProperty.call(v, k);

const objectAt = (from, keys, creates) => {
  let cur = from;
  for (const key of keys) {
    if (!hasOwn(cur, key)) {
      if (!creates) return null;
      put(cur, key, {});
    }
    if (!isPlainObj(cur[key])) {
      if (!creates) return null;
      throw new Error("meh.state: " + key + " isn't an object");
    }
    cur = cur[key];
  }
  return cur;
};

const applyOp = (state, op) => {
  const kind = op && op.op;
  if (kind === "replace_root") {
    if (!isPlainObj(op.value)) throw new Error("meh.state: replace_root needs an object");
    return cloneObj(op.value);
  }
  if (kind !== "set" && kind !== "delete" && kind !== "merge") {
    throw new Error("meh.state: unknown operation " + String(kind));
  }
  const path = op.path;
  if (!Array.isArray(path) || path.length > MAX_STATE_DEPTH || !path.every((k) => typeof k === "string")) {
    throw new Error("meh.state: path has to be a list of up to " + MAX_STATE_DEPTH + " keys");
  }
  const leaf = path[path.length - 1];
  if (kind === "set") {
    if (op.value === undefined) throw new Error("meh.state: set needs a value");
    if (path.length === 0) {
      if (!isPlainObj(op.value)) throw new Error("meh.state: the whole state has to be an object");
      return cloneObj(op.value);
    }
    put(objectAt(state, path.slice(0, -1), true), leaf, cloneObj(op.value));
  } else if (kind === "delete") {
    if (path.length === 0) throw new Error("meh.state: the whole state can't be deleted");
    const parent = objectAt(state, path.slice(0, -1), false);
    if (parent) delete parent[leaf];
  } else {
    if (!isPlainObj(op.value)) throw new Error("meh.state: merge needs an object");
    const target = objectAt(state, path, true);
    for (const [k, v] of Object.entries(cloneObj(op.value))) put(target, k, v);
  }
  return state;
};

const depthOf = (state) => {
  let deepest = 0;
  const left = [[state, 1]];
  while (left.length) {
    const [value, depth] = left.pop();
    deepest = Math.max(deepest, depth);
    if (value !== null && typeof value === "object") for (const its of Object.values(value)) left.push([its, depth + 1]);
  }
  return deepest;
};

const applyLocalOps = (state, ops) => {
  if (!Array.isArray(ops)) throw new Error("meh.state.mutate needs a list of operations");
  if (ops.length > MAX_OPS) throw new Error("meh.state: up to " + MAX_OPS + " operations at once");
  const next = ops.reduce(applyOp, cloneObj(state));
  if (depthOf(next) > MAX_STATE_DEPTH) throw new Error("meh.state: the state can be up to " + MAX_STATE_DEPTH + " levels deep");
  if (new TextEncoder().encode(JSON.stringify(next)).length > MAX_STATE_BYTES) throw new Error("meh.state: the state can be up to 1 MiB");
  return next;
};

const diffToOps = (before, after, prefix) => {
  const ops = [];
  for (const k of new Set([...Object.keys(before), ...Object.keys(after)])) {
    const path = prefix.concat([k]);
    if (!hasOwn(after, k)) ops.push({ op: "delete", path });
    else if (!hasOwn(before, k)) ops.push({ op: "set", path, value: after[k] });
    else if (JSON.stringify(before[k]) === JSON.stringify(after[k])) continue;
    else if (isPlainObj(before[k]) && isPlainObj(after[k])) ops.push(...diffToOps(before[k], after[k], path));
    else ops.push({ op: "set", path, value: after[k] });
  }
  return ops;
};

const changeToOps = (state, fn) => {
  if (typeof fn !== "function") throw new Error("meh.state.change needs a function");
  const draft = cloneObj(state);
  fn(draft);
  return diffToOps(state, cloneObj(draft), []);
};
