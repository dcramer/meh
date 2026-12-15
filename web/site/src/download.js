// Which build to offer. Browsers say which system they're on, but not always which chip.

export const BUILDS = {
  "mac-arm64": ["macOS", "Apple silicon"],
  "mac-x64": ["macOS", "Intel"],
  "windows-x64": ["Windows", "64-bit. Agents run in WSL."],
  "linux-x64": ["Linux", "x86_64"],
  "linux-arm64": ["Linux", "arm64"],
};

/** What the browser says straight away. A phone gets the build its owner most likely needs. */
export function guess({ userAgent, maxTouchPoints }) {
  if (/Android/.test(userAgent)) return { build: "windows-x64", phone: true };
  if (/iPhone|iPad|iPod/.test(userAgent)) return { build: "mac-arm64", phone: true };
  if (/Windows/.test(userAgent)) return { build: "windows-x64", phone: false };
  // An iPad says it's a Mac, but no Mac has a touchscreen.
  if (/Mac/.test(userAgent)) return { build: "mac-arm64", phone: maxTouchPoints > 1 };
  return { build: /aarch64|arm64/i.test(userAgent) ? "linux-arm64" : "linux-x64", phone: false };
}

/** The same, once the browser has said which chip. Safari and Firefox never do. */
export async function look(navigator) {
  const { build, phone } = guess(navigator);
  const system = build.split("-")[0];
  if (phone || system === "windows" || !navigator.userAgentData?.getHighEntropyValues) return build;
  try {
    const { architecture } = await navigator.userAgentData.getHighEntropyValues(["architecture"]);
    if (architecture) return `${system}-${architecture === "arm" ? "arm64" : "x64"}`;
  } catch {}
  return build;
}

export function offer(get) {
  const link = get.querySelector(".download a");
  const more = get.querySelector(".download button");
  const systems = get.querySelector(".systems");
  const choices = [...systems.querySelectorAll("button")];
  let chosen = false;

  const show = (build) => {
    const [system, chip] = BUILDS[build];
    link.href = `/download/${build}`;
    link.querySelector("b").textContent = `Download for ${system}`;
    link.querySelector("small").textContent = chip;
    for (const choice of choices) choice.ariaPressed = String(choice.value === build);
  };
  const open = (yes) => {
    systems.hidden = !yes;
    more.ariaExpanded = String(yes);
  };

  const { build, phone } = guess(navigator);
  show(build);
  get.querySelector(".phone").hidden = !phone;
  look(navigator).then((build) => chosen || show(build));

  more.hidden = false;
  more.addEventListener("click", () => open(systems.hidden));
  for (const choice of choices) {
    choice.addEventListener("click", () => {
      chosen = true;
      show(choice.value);
      open(false);
      link.focus();
    });
  }
  get.addEventListener("keydown", (event) => {
    if (event.key !== "Escape" || systems.hidden) return;
    open(false);
    more.focus();
  });
  get.addEventListener("focusout", ({ relatedTarget }) => {
    if (relatedTarget && !get.contains(relatedTarget)) open(false);
  });
  document.addEventListener("pointerdown", ({ target }) => {
    if (!get.contains(target)) open(false);
  });
}
