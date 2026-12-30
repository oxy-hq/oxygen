/**
 * The report a person reads: one HTML file with everything in it, to open, to
 * send on or to attach.
 *
 * What broke comes first, then the points, as pictures. What was left out is in
 * it as well, with the reason, and every step of every run: nothing here has to
 * be believed.
 */

import { PAGE_SCRIPTS } from "../generated/page-scripts.js";
import type { Viewport } from "../local-app/pages.js";
import { cropsOf } from "./crops.js";
import type { Fault } from "./faults.js";
import type { FirstUse } from "./first-user.js";
import type { Box } from "./in-page.js";
import type { Mark } from "./marks.js";
import { nameOf, type Point, whereSeen } from "./points.js";
import { REPORT_STYLE } from "./report-style.js";
import type { Run } from "./run.js";
import { gaveUp, headingsOf, NOT_CHECKED, WHAT_IS_REAL } from "./say.js";
import type { Step } from "./screen.js";
import type { Place } from "./second-look.js";

const escaped = (text: string): string =>
  text
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;");

const idOf = (run: Run, { n }: Step): string => `run-${run.number}-step-${n}`;

/** Room between the words and the line around them. */
const RING = 5;

const ring = ({ x, y, width, height, isThere }: Mark): string =>
  `<rect class="mark${isThere ? "" : " rough"}" x="${x - RING}" y="${y - RING}" width="${width + 2 * RING}" height="${height + 2 * RING}"/>`;

/** The part `view` of a step's screen, with what is drawn over it. */
function picture({ look }: Step, screen: Viewport, view: Box, over: string): string {
  const data = `data:image/webp;base64,${look.webp.toString("base64")}`;
  return `<svg viewBox="${view.x} ${view.y} ${view.width} ${view.height}" aria-hidden="true"><image width="${screen.width}" height="${screen.height}" href="${data}"/>${over}</svg>`;
}

/** Each place as a link to that step. */
const links = (places: Fault["seen"]): string =>
  places.map((place) => `<a href="#${idOf(place.run, place.step)}">${nameOf(place)}</a>`).join(" ");

const broken = ({ what, file, seen }: Fault): string =>
  `<li>${escaped(what)}<br><span class="muted">${file ? `${escaped(file)} · ` : ""}${links(seen)}</span></li>`;

function card(point: Point, index: number): string {
  const [claim] = point.claims;
  const shots = cropsOf(point).map(({ places, view }) => {
    const [{ run, step }] = places;
    const over = places.map(({ mark }) => ring(mark)).join("");
    return `<a href="#${idOf(run, step)}" aria-label="Show the whole screen">${picture(step, run.viewport, view, over)}</a>`;
  });
  return `<article class="point">
<div class="shots">${shots.join("")}</div>
<h2><span class="number">${index + 1}</span><span>${escaped(point.title)}</span></h2>
<p class="words">“${escaped(claim?.point.words ?? "")}”</p>
<p class="muted">${links(whereSeen(point))}</p>
</article>`;
}

const clock = (seconds: number): string =>
  `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;

/** A run as a row of its screens, to go through or to play. The dot is where it presses next. */
function film(run: Run, marked: Place[]): string {
  const { number, viewport, steps, account } = run;
  const whole = { x: 0, y: 0, width: viewport.width, height: viewport.height };
  const frames = steps.map((step, index) => {
    const next = steps[index + 1]?.place;
    const dot = next ? `<circle class="next" cx="${next[0]}" cy="${next[1]}" r="16"/>` : "";
    const marks = marked.filter((place) => place.step === step).map(({ mark }) => ring(mark));
    return `<figure id="${idOf(run, step)}">${picture(step, viewport, whole, marks.join("") + dot)}<figcaption><b>${escaped(step.why)}</b><br><span class="muted">${step.n} of ${steps.length} · ${clock(step.at)}</span></figcaption></figure>`;
  });
  return `<article class="run" style="flex:${(viewport.width / viewport.height).toFixed(2)} 1 0">
<div class="film" tabindex="0" role="region" aria-label="The steps of run ${number}">${frames.join("\n")}</div>
<div class="told">
<h3>Run ${number}, ${viewport.name}: ${account.done ? "job done" : "gave up"}</h3>
<button class="play" type="button">Play</button>
<p class="muted">${escaped(account.result)}</p>
</div>
</article>`;
}

function fold(summary: string, lines: string[]): string {
  if (lines.length === 0) return "";
  const items = lines.map((line) => `<li>${line}</li>`).join("");
  return `<details><summary>${summary}</summary><ul>${items}</ul></details>`;
}

const inItsWords = ({ number, account }: Run): string =>
  `<p>Run ${number}: “${escaped(account.result)}”</p>`;

const withReason = (point: Point): string =>
  `${escaped(point.title)} · ${links(whereSeen(point))}<br><span class="muted">${escaped(point.reason)}</span>`;

export function reportOf(use: FirstUse): string {
  const { app, job, day, runs, brokeOff, faults, points, more, leftOut, gaps, unchecked } = use;
  const marked = points.flatMap(({ shown }) => shown);
  const headings = headingsOf(use);
  const over = (heading: string) => heading && `<h2 class="section">${heading}</h2>`;
  const notChecked = `No second look: ${unchecked}. A point may be wrong, or come only from the made-up rows.`;
  const missing = unchecked ? [...brokeOff, notChecked] : brokeOff;
  return `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>First user of ${escaped(app)}</title>
<style>${REPORT_STYLE}</style>
</head>
<body>
<main>
<header>
<p class="eyebrow">${escaped(app)}</p>
<h1>${headings.first}</h1>
${gaveUp(use).map(inItsWords).join("\n")}
<p class="muted">An AI, not a customer, used the app for the first time. It saw only the screen. ${WHAT_IS_REAL}</p>
<p class="muted">Its job: “${escaped(job)}”</p>
${missing.map((line) => `<p class="unchecked">${escaped(line)}</p>`).join("\n")}
</header>
${over(headings.broken)}
<ul class="broken">${faults.map(broken).join("\n")}</ul>
${over(headings.points)}
<section class="points">${points.map(card).join("\n")}</section>
<h2 class="section">How it went</h2>
<section class="runs">${runs.map((run) => film(run, marked)).join("\n")}</section>
<section class="folds">
${fold(`${more.length} more${unchecked ? ` ${NOT_CHECKED}` : ", true and smaller"}`, more.map(withReason))}
${fold(`${leftOut.length} left out after a second look`, leftOut.map(withReason))}
${fold("What got no answer, or could not be made up", gaps.map(escaped))}
</section>
<footer class="muted">Made by oxyc first-user. For the app it was ${day}. Only your own Claude saw these screens, and nothing is blocked: you decide.</footer>
</main>
<script>${PAGE_SCRIPTS["first-user"]}</script>
</body>
</html>
`;
}
