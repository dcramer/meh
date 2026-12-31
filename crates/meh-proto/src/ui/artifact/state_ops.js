const MAX_STATE_DEPTH = 32;
const cloneObj = (v) => JSON.parse(JSON.stringify(v));
const isSafeKey = (k) => k !== "__proto__" && k !== "constructor" && k !== "prototype";
const isPlainObj = (v) => v !== null && typeof v === "object" && !Array.isArray(v);
const hasOwn = (v, k) => Object.prototype.hasOwnProperty.call(v, k);

const objectAt = (from, keys, creates) => {
  let cur = from;
  for (const key of keys) {
    if (!hasOwn(cur, key)) {
      if (!creates) return null;
      cur[key] = {};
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
  if (!Array.isArray(path) || path.length > MAX_STATE_DEPTH || !path.every((k) => typeof k === "string" && isSafeKey(k))) {
    throw new Error("meh.state: path has to be a list of up to " + MAX_STATE_DEPTH + " keys");
  }
  const leaf = path[path.length - 1];
  if (kind === "set") {
    if (op.value === undefined) throw new Error("meh.state: set needs a value");
    if (path.length === 0) {
      if (!isPlainObj(op.value)) throw new Error("meh.state: the whole state has to be an object");
      return cloneObj(op.value);
    }
    objectAt(state, path.slice(0, -1), true)[leaf] = cloneObj(op.value);
  } else if (kind === "delete") {
    if (path.length === 0) throw new Error("meh.state: the whole state can't be deleted");
    const parent = objectAt(state, path.slice(0, -1), false);
    if (parent) delete parent[leaf];
  } else {
    if (!isPlainObj(op.value)) throw new Error("meh.state: merge needs an object");
    const target = objectAt(state, path, true);
    for (const [k, v] of Object.entries(cloneObj(op.value))) {
      if (!isSafeKey(k)) throw new Error("meh.state: " + k + " can't be a key");
      target[k] = v;
    }
  }
  return state;
};

const applyLocalOps = (state, ops) => {
  if (!Array.isArray(ops)) throw new Error("meh.state.mutate needs a list of operations");
  return ops.reduce(applyOp, cloneObj(state));
};

const diffToOps = (before, after, prefix) => {
  const ops = [];
  for (const k of new Set([...Object.keys(before), ...Object.keys(after)])) {
    if (!isSafeKey(k)) continue;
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
