export const SESSION_GONE = 2;

export class Refused extends Error {
  constructor(code, why) {
    super(why);
    this.code = code;
  }
}

export const later = () => {
  const it = {};
  it.promise = new Promise((resolve, reject) => Object.assign(it, { resolve, reject }));
  it.promise.catch(() => {});
  return it;
};
