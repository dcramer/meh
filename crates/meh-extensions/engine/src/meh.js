export const extension = (it) => it;

const view = (kind) => (about) => ({ view: kind, ...about });

export const ui = {
  under: (up, view) => ({ ...view, up }),
  column: (...children) => view("column")({ children: children.flat().filter(Boolean) }),
  heading: (text) => view("heading")({ text }),
  text: (text) => view("text")({ text }),
  quiet: (text) => view("quiet")({ text }),
  facts: (facts) => view("facts")({ rows: Object.entries(facts) }),
  rows: (rows) => view("rows")({ rows }),
  diff: (path, text) => view("diff")({ path, text }),
  code: (path, text) => view("code")({ path, text }),
  meter: (label, percent) => view("meter")({ label, percent }),
  nothing: (title, text) => view("nothing")({ title, text }),
  buttons: (...buttons) => view("buttons")({ buttons: buttons.flat().filter(Boolean) }),
  button: (label, does, { about, ...more } = {}) => ({ label, action: { does, about }, ...more }),
  link: (label, link) => ({ label, link }),
};
