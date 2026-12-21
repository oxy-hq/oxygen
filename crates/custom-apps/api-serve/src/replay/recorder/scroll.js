// Part of the session recorder (`recorder.js`; assembled by `replay::script`):
// where a page scrolls, and how far down a screen the person got.
//
// Not always the document. An app inside the SDK shell scrolls
// `.oxy-shell__main` while <html> and <body> stay the height of the window,
// so page coordinates would put every click on the first screen and every
// visit at 100 % depth. Clicks are therefore placed inside their nearest
// scrolling ancestor (named in `sc`, a selector the console can find in the
// replay), and scroll depth follows whichever large region actually scrolls.
//
// `oxy-scroll` is reported when the screen changes and when the page is
// hidden, with the deepest point reached and the window width at that point.
// What does not count as the person scrolling: a region or page that does not
// overflow vertically (a sideways table), the page moving under an iOS
// keyboard (a scroll within 600 ms of a field taking focus, with no touch or
// wheel), and a scroll before any gesture after a report (momentum, or the
// position a returning tab restores). A visit with no scroll at all is
// measured on the region under the middle of the window. A later report on
// the same screen goes only when it is deeper.
function oxyReplayScroll(ctx) {
  var KEYBOARD_MS = 600;
  var cut = ctx.privacy.cut;

  /** Does `el` overflow vertically (it has somewhere to scroll to)? */
  function overflows(el) {
    return el.scrollHeight > el.clientHeight + 2;
  }

  /** Does `el` scroll its own content vertically? */
  function scrolls(el) {
    if (!el || el.nodeType !== 1 || !overflows(el)) return false;
    var overflow = getComputedStyle(el).overflowY;
    return overflow === "auto" || overflow === "scroll" || overflow === "overlay";
  }

  /** The nearest ancestor of `el` that scrolls, or null for the document. */
  function scrollerOf(el) {
    for (var node = el; node && node !== document.body && node !== document.documentElement; node = node.parentElement) {
      if (scrolls(node)) return node;
    }
    return null;
  }

  /** A CSS selector for `el` the console can find in the replay: tag, id or
   *  up to two classes, for it and two ancestors, every name escaped (a
   *  Tailwind class like `md:flex` is not a selector until it is). */
  function selectorOf(el) {
    var esc = window.CSS && CSS.escape ? CSS.escape : function (v) { return v; };
    var parts = [];
    for (var depth = 0; el && el.nodeType === 1 && depth < 3; depth += 1, el = el.parentElement) {
      var name = el.tagName.toLowerCase();
      if (el.id) {
        parts.unshift(name + "#" + esc(el.id));
        break;
      }
      var cls = (typeof el.className === "string" ? el.className : "").trim().split(/\s+/).filter(Boolean).slice(0, 2);
      parts.unshift(name + cls.map(function (c) { return "." + esc(c); }).join(""));
    }
    return cut(parts.join(" > "), 300);
  }

  /** The current screen's visit: its path, the deepest point (`depth`, with
   *  the height and window width there) and the depth already reported. */
  var visit = newVisit();
  var pending = null;
  /** Scrolls count; off after a report until the next gesture. */
  var armed = true;
  /** When a field took focus, and whether a touch or wheel followed. */
  var focusAt = 0;
  var gestureSinceFocus = true;

  function newVisit() {
    return { path: ctx.currentPath(), depth: 0, height: 0, vw: 0, reported: 0 };
  }

  /** How far down `target` (an element, or null for the document) the view
   *  is, as `{ depth, height }`, or null when it does not count. */
  function reach(target) {
    if (target && target.nodeType === 1) {
      // A region counts only when it is most of the window: a scrolling list in
      // a card is not "how far down the screen" anyone got.
      if (target.clientHeight < window.innerHeight * 0.5 || !overflows(target)) return null;
      return { depth: (target.scrollTop + target.clientHeight) / target.scrollHeight, height: target.scrollHeight };
    }
    var doc = document.documentElement;
    if (doc.scrollHeight <= window.innerHeight + 2) return null;
    return { depth: (window.scrollY + window.innerHeight) / doc.scrollHeight, height: doc.scrollHeight };
  }

  function measure(target) {
    pending = null;
    var at = reach(target);
    if (!at || Math.min(1, at.depth) <= visit.depth) return;
    visit.depth = Math.min(1, at.depth);
    visit.height = at.height;
    visit.vw = window.innerWidth;
  }

  /** A visit with no scroll: the region under the middle of the window, or
   *  the document when that is what scrolls. */
  function measureStill() {
    var middle = document.elementFromPoint(window.innerWidth / 2, window.innerHeight / 2);
    measure(scrollerOf(middle));
  }

  function report() {
    if (!visit.depth && !visit.reported) measureStill();
    if (visit.depth > visit.reported) {
      ctx.custom("oxy-scroll", { path: visit.path, depth: Math.round(visit.depth * 100), vw: visit.vw, dh: visit.height });
      visit.reported = visit.depth;
    }
    armed = false;
    if (ctx.currentPath() !== visit.path) visit = newVisit();
  }

  function onScroll(e) {
    if (pending || !armed) return;
    if (Date.now() - focusAt < KEYBOARD_MS && !gestureSinceFocus) return;
    var target = e.target === document ? null : e.target;
    pending = requestAnimationFrame(function () {
      measure(target);
    });
  }

  function onGesture(e) {
    armed = true;
    if (e.type === "touchstart" || e.type === "touchmove" || e.type === "wheel") gestureSinceFocus = true;
  }

  function onFocusIn(e) {
    var t = e.target;
    if (!t || !t.tagName || !(/^(INPUT|TEXTAREA|SELECT)$/.test(t.tagName) || t.isContentEditable)) return;
    focusAt = Date.now();
    gestureSinceFocus = false;
  }

  function watch() {
    var opts = { passive: true, capture: true };
    // Capture: a region's scroll event does not bubble, but it does pass the
    // document on its way down.
    document.addEventListener("scroll", onScroll, opts);
    ["touchstart", "touchmove", "wheel", "keydown", "pointerdown"].forEach(function (type) {
      window.addEventListener(type, onGesture, opts);
    });
    document.addEventListener("focusin", onFocusIn, true);
  }

  return { scrollerOf: scrollerOf, selectorOf: selectorOf, report: report, watch: watch };
}
