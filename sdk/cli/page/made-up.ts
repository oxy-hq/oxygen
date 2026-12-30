/**
 * The mark "Made-up data" on every page `oxyc demo` opens, so that nobody takes
 * a number on the screen, or in a picture of it, for a customer's own.
 *
 * A narrow tab in the middle of the right edge: screens keep that edge free, at
 * a desk and on a phone. It takes no clicks, and the app's styles and scripts do
 * not reach it.
 */

const LOOK = `
  writing-mode: vertical-rl; font: 600 11px/14px system-ui, sans-serif; padding: 8px 0;
  border-radius: 6px 0 0 6px; color: #1c1917; background: #fde047;
  box-shadow: 0 0 0 1px rgb(28 25 23 / 0.25);
`;

/** The browser's own style for a popover, and whatever the app says about every element, give way. */
const PLACE = {
  all: "initial",
  position: "fixed",
  inset: "50% 0 auto auto",
  transform: "translateY(-50%)",
  "pointer-events": "none"
};

const mark = document.createElement("span");
mark.textContent = "Made-up data";
mark.style.cssText = LOOK;

const host = document.createElement("oxyc-made-up");
host.attachShadow({ mode: "closed" }).append(mark);
host.popover = "manual";
for (const [name, value] of Object.entries(PLACE)) host.style.setProperty(name, value, "important");

function show(): void {
  document.documentElement.append(host);
  host.showPopover();
}

document.addEventListener("DOMContentLoaded", () => {
  show();
  // A dialog goes on top of everything that was there before it, so the mark goes up again.
  const opened = { subtree: true, attributeFilter: ["open"] };
  new MutationObserver(show).observe(document.documentElement, opened);
});

export {};
