const things = (across, down) => [
  { is: "log", name: "api", text: "Project", at: [across[0], down[0]] },
  { is: "moon", name: "Work Claude", text: "Profile", at: [across[1], down[0]] },
  { is: "far", name: "Linear", text: "Connector", at: [across[0], down[1]] },
  { is: "planet", name: "build-02", text: "Device", at: [across[1], down[1]] },
];
const home = (across, down) => [
  { is: "moon", name: "My Codex", text: "Profile", at: [across[0], down[0]] },
  { is: "log", name: "blog", text: "Project", at: [across[1], down[0]] },
  { is: "planet", name: "laptop", text: "Device", at: [(across[0] + across[1]) / 2, down[1]] },
];

export const groups = {
  wide: {
    size: [736, 372],
    rings: [[246, 190, 236, 172], [490, 190, 236, 172]],
    titles: [["Work", 206, 56], ["Home", 530, 56], ["In no group", 368, 116]],
    things: [...things([94, 196], [112, 226]), ...home([540, 642], [112, 226]), { is: "craft", name: "Playwright", text: "For both", at: [368, 170] }],
  },
  narrow: {
    size: [350, 740],
    rings: [[175, 236, 170, 228], [175, 504, 170, 228]],
    titles: [["Work", 175, 44], ["Home", 175, 712], ["In no group", 175, 302]],
    things: [...things([102, 248], [84, 192]), ...home([90, 260], [482, 590]), { is: "craft", name: "Playwright", text: "For both", at: [175, 346] }],
  },
};
