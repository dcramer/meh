const bytes = (...all) => new Uint8Array(all).buffer;
const round = () => {
  const it = {};
  it.it = it;
  return it;
};
const later = Promise.resolve(1);
const odd = () => Promise.reject(new TypeError("odd"));

export const fine = {
  "ok 1": (assert) => assert.ok(1),
  "NaN is NaN": (assert) => assert.equal(NaN, NaN),
  "text that fits": (assert) => assert.match("abc", /b/),
  "fields in another order": (assert) => assert.deepEqual({ b: [1, { c: null }], a: 1 }, { a: 1, b: [1, { c: null }] }),
  "a map and a set": (assert) => assert.deepEqual(new Map([[{ a: 1 }, new Set([1, 2])]]), new Map([[{ a: 1 }, new Set([2, 1])]])),
  "one time": (assert) => assert.deepEqual(new Date(5), new Date(5)),
  "the same bytes": (assert) => assert.deepEqual(bytes(1, 2), bytes(1, 2)),
  "what holds itself": (assert) => assert.deepEqual(round(), round()),
  "one promise": (assert) => assert.deepEqual({ later }, { later }),
  "the same cause": (assert) => assert.deepEqual(new Error("a", { cause: { b: 1 } }), new Error("a", { cause: { b: 1 } })),
  "fails with a kind": (assert) => assert.rejects(odd(), TypeError),
  "fails with words": (assert) => assert.rejects(odd(), /^TypeError: odd$/),
  "fails with fields": (assert) => assert.rejects(odd(), { name: "TypeError", message: "odd" }),
  "fails with a field that fits": (assert) => assert.rejects(odd(), { message: /od/ }),
  "fails as a function says": (assert) => assert.rejects(odd(), (it) => it.message === "odd"),
  "fails later": (assert) => assert.rejects(async () => odd()),
};

export const wrong = {
  "ok nothing": (assert) => assert.ok(""),
  "0 and -0": (assert) => assert.equal(0, -0),
  "text and a number": (assert) => assert.equal("1", 1),
  "text that doesn't fit": (assert) => assert.match("abc", /x/),
  "a field that's undefined": (assert) => assert.deepEqual({ a: undefined }, {}),
  "a list and an object": (assert) => assert.deepEqual([1], { 0: 1 }),
  "a shorter list": (assert) => assert.deepEqual([1, 2], [1]),
  "a hole in a list": (assert) => assert.deepEqual([, 1], [undefined, 1]),
  "another set": (assert) => assert.deepEqual(new Set([1]), new Set([2])),
  "another map": (assert) => assert.deepEqual(new Map([[1, 2]]), new Map([[1, 3]])),
  "another time": (assert) => assert.deepEqual(new Date(5), new Date(6)),
  "another error": (assert) => assert.deepEqual(new Error("a"), new Error("b")),
  "another cause": (assert) => assert.deepEqual(new Error("a", { cause: 1 }), new Error("a", { cause: 2 })),
  "other bytes": (assert) => assert.deepEqual(bytes(1, 2), bytes(1, 3)),
  "another promise": (assert) => assert.deepEqual(Promise.resolve(1), Promise.resolve(1)),
  "another pattern": (assert) => assert.deepEqual(/a/g, /a/i),
  "it didn't fail": (assert) => assert.rejects(later),
  "another kind of failure": (assert) => assert.rejects(odd(), RangeError),
  "a field that isn't so": (assert) => assert.rejects(odd(), { message: "even" }),
  "nothing to look for": (assert) => assert.rejects(odd(), {}),
  "it threw before there was a promise": (assert) =>
    assert.rejects(() => {
      throw new TypeError("odd");
    }, TypeError),
  "no promise at all": (assert) => assert.rejects(() => 1),
};
