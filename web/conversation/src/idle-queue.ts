const tasks: (() => void)[] = [];
let asked = false;

export function whenIdle(task: () => void) {
  tasks.push(task);
  ask();
}

function ask() {
  if (asked || !tasks.length) return;
  asked = true;
  if ("requestIdleCallback" in window) requestIdleCallback((left) => run(() => left.timeRemaining() > 2), { timeout: 500 });
  else setTimeout(() => {
    const end = performance.now() + 4;
    run(() => performance.now() < end);
  }, 32);
}

function run(more: () => boolean) {
  asked = false;
  do tasks.shift()?.();
  while (tasks.length && more());
  ask();
}
