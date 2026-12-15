// The button is hidden in the HTML, because it can't do anything without this.
const command = document.querySelector(".command code");
const button = document.querySelector(".command button");

if (navigator.clipboard) button.hidden = false;

button.addEventListener("click", async () => {
  try {
    await navigator.clipboard.writeText(command.textContent);
    button.textContent = "Copied";
    setTimeout(() => (button.textContent = "Copy"), 2000);
  } catch {
    getSelection().selectAllChildren(command);
  }
});
