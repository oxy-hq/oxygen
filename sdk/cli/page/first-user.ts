/**
 * The player in the report of `oxyc first-user`: runs in the reader's browser.
 *
 * A run is a row of its screens that scrolls from one to the next. Playing it is
 * scrolling it, so without this script nothing is lost but the button.
 */

/** Long enough to see where the dot is, and what came of it. */
const STEP_MS = 1100;

for (const film of document.querySelectorAll<HTMLElement>(".film")) {
  const button = film.nextElementSibling?.querySelector(".play") as HTMLButtonElement;
  const isAtEnd = () =>
    film.scrollLeft + film.clientWidth > film.scrollWidth - film.clientWidth / 2;
  let timer = 0;
  const stop = () => {
    clearInterval(timer);
    timer = 0;
    button.textContent = "Play";
  };
  const next = () => {
    film.scrollBy({ left: film.clientWidth });
    if (isAtEnd()) stop();
  };
  button.addEventListener("click", () => {
    if (timer) return stop();
    if (isAtEnd()) film.scrollTo({ left: 0 });
    timer = window.setInterval(next, STEP_MS);
    button.textContent = "Pause";
  });
}

export {};
