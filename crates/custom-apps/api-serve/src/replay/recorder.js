// The platform's session recorder, served after the vendored rrweb build as
// `<app-base>/__oxy/replay.js` (see `replay::script`). The injected runtime
// loads it only when the serving build turned `insights.replay` on and did
// not opt out of usage analytics.
//
// This file is the recorder's start: its settings, what a screen is, and the
// wiring. The rest is in parts under `recorder/`, one factory each
// (`function oxyReplayX(ctx)`), which `replay::script` serves before this file
// inside one function scope, so none of their names reaches `window`.
//
// What it records, and what it never does:
//
//   - The page, as rrweb records it: a snapshot of the DOM, then every change,
//     scroll, click and tap. Every input VALUE is masked, whatever the input's
//     type; for a radio or a checkbox, which one is checked stays visible, its
//     value does not. Text inside an element matching the app's `mask`
//     selectors, `[data-oxy-mask]`, `.oxy-mask` or any contenteditable is
//     replaced with `*`, and only structural attributes survive there; an
//     element matching `block`, `[data-oxy-block]` or `.oxy-block` is left out
//     and plays back as an empty box of its size. The masking happens HERE, in
//     the browser (`recorder/privacy.js`), so masked text never leaves the
//     device.
//   - Events of its own, as rrweb custom events, so the player and the session
//     list can mark them: `oxy-nav` (a client-side route change), `oxy-error`
//     (an uncaught error's name and first 300 characters), `oxy-network` (a
//     request's method, path WITHOUT its query, status and duration; never a
//     header or a body), `oxy-click` (where a click or tap landed),
//     `oxy-dead-click` (a click nothing answered within a second), `oxy-rage`
//     (three quick clicks on one spot nothing answered), `oxy-scroll` (how far
//     down a screen the person got), `oxy-visibility` (the page hidden, shown
//     again or gone) and `oxy-meta` (this recorder's revision, and a snapshot
//     taken again after a lost chunk).
//   - Three more for the console's filters and form analytics: `oxy-tags`
//     (what the app said about the session through `window.oxyReplay.tag`),
//     `oxy-field` (a form field focused, then left: its name, the time spent
//     and WHETHER it held something, never what) and `oxy-form` (a form
//     submitted, or `window.oxyReplay.formDone()`).
//
// An element is named (`el`) by its `data-oxy-click`, test id, id or place in
// the page, never by any text. Every event that names a screen names it the
// way the server stores it (`replay::screens`): the path under the app's base
// (or under `/a/<slug>/` on an org subdomain), its query dropped except the
// parameters the build lists in `insights.screenParams`. The survey widget
// (`widget.js`) carries the same rule.
//
// Failure is silent by design: the recorder must never break, slow down or
// surface in the app it records. Every entry point is wrapped, rrweb's own
// errors are swallowed by `errorHandler`, and a send that keeps failing is
// given up after two resends.
(function () {
  "use strict";

  var lib = window.rrwebRecord;
  // The vendored build leaves a global behind; nothing else should find it.
  try {
    delete window.rrwebRecord;
  } catch (e) {
    window.rrwebRecord = undefined;
  }
  var app = window.__OXY_APP__;
  if (!lib || !lib.record || !app || !app.insights || !app.insights.replay) return;
  if (window.__OXY_REPLAY__) return;
  // The survey widget reads `rid` so an answer can open the session it came from.
  window.__OXY_REPLAY__ = {};

  var record = lib.record;
  var base = app.basePath || "/";
  /** The prefix an org subdomain serves this app under (`/a/<slug>/`). */
  var orgBase = app.slug ? "/a/" + app.slug + "/" : null;

  var rid = newId();
  window.__OXY_REPLAY__.rid = rid;
  var started = false;

  function newId() {
    if (window.crypto && crypto.randomUUID) return crypto.randomUUID();
    var b = new Uint8Array(16);
    crypto.getRandomValues(b);
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    var h = Array.prototype.map.call(b, function (x) {
      return (x + 0x100).toString(16).slice(1);
    }).join("");
    return h.slice(0, 8) + "-" + h.slice(8, 12) + "-" + h.slice(12, 16) + "-" + h.slice(16, 20) + "-" + h.slice(20);
  }

  /** Query parameters that are part of a screen (`insights.screenParams`). */
  function screenParams() {
    return (app.insights.screenParams || []).filter(function (k) {
      return typeof k === "string" && /^[A-Za-z0-9_.-]{1,40}$/.test(k);
    });
  }

  /** `path` under the app's base, or under `/a/<slug>/` on an org subdomain. */
  function underBase(path) {
    if (base !== "/" && path.indexOf(base) === 0) return "/" + path.slice(base.length);
    if (orgBase && path.indexOf(orgBase) === 0) return "/" + path.slice(orgBase.length);
    return path;
  }

  /** The screen the page is on: its path under the base, and the build's screen
   *  parameters in the build's order, encoded as a form. A parameter that would
   *  take the screen past 256 characters is left out, as the server does. */
  function currentPath() {
    var p = underBase(location.pathname || "/").slice(0, 256);
    var keys = screenParams();
    if (!keys.length || !location.search) return p;
    var query = new URLSearchParams(location.search);
    var kept = new URLSearchParams();
    var screen = p;
    keys.forEach(function (key) {
      var value = query.get(key);
      if (!value) return;
      kept.append(key, Array.from(value).slice(0, 60).join(""));
      var candidate = p + "?" + kept.toString();
      if (candidate.length > 256) kept.delete(key);
      else screen = candidate;
    });
    return screen;
  }

  function custom(tag, payload) {
    if (!started || ctx.transport.isStopped()) return;
    try {
      record.addCustomEvent(tag, payload);
    } catch (e) {
      /* not recording yet */
    }
  }

  // The parts (`recorder/*.js`), each a factory over this shared context, in
  // the order `replay::script` serves them. A part reaches another through
  // `ctx`, never through a global.
  var ctx = { app: app, base: base, rid: rid, record: record, currentPath: currentPath, custom: custom };
  ctx.privacy = oxyReplayPrivacy(ctx);
  ctx.transport = oxyReplayTransport(ctx);
  ctx.scroll = oxyReplayScroll(ctx);
  ctx.clicks = oxyReplayClicks(ctx);
  ctx.marks = oxyReplayMarks(ctx);
  ctx.visibility = oxyReplayVisibility(ctx);
  ctx.network = oxyReplayNetwork(ctx);

  function watchNavigation() {
    var last = currentPath();
    var changed = function () {
      var now = currentPath();
      if (now !== last) {
        ctx.clicks.answer();
        ctx.scroll.report();
        last = now;
        custom("oxy-nav", { path: now });
      }
    };
    ["pushState", "replaceState"].forEach(function (name) {
      var original = history[name];
      if (typeof original !== "function") return;
      history[name] = function () {
        var result = original.apply(this, arguments);
        try {
          changed();
        } catch (e) {
          /* never break navigation */
        }
        return result;
      };
    });
    window.addEventListener("popstate", changed);
  }

  function watchErrors() {
    var report = function (name, message) {
      custom("oxy-error", {
        name: ctx.privacy.cut(name || "Error", 80),
        message: ctx.privacy.cut(message || "", 300),
        path: currentPath()
      });
    };
    window.addEventListener("error", function (e) {
      if (e && e.error) report(e.error.name, e.error.message);
      else if (e && e.message) report("Error", e.message);
    });
    window.addEventListener("unhandledrejection", function (e) {
      var r = e && e.reason;
      report(r && r.name ? r.name : "UnhandledRejection", r && r.message ? r.message : String(r));
    });
  }

  // ── start ─────────────────────────────────────────────────────────────────

  try {
    var options = ctx.privacy.options();
    options.emit = function (event) {
      if (ctx.transport.isStopped()) return;
      ctx.privacy.scrub(event);
      ctx.clicks.note(event);
      ctx.transport.push(event);
    };
    options.recordCanvas = false;
    options.collectFonts = false;
    options.inlineImages = false;
    options.slimDOMOptions = "all";
    options.sampling = { mousemove: 100, scroll: 150, media: 800, input: "last" };
    options.errorHandler = function () {
      return true;
    };
    ctx.transport.onStop(record(options));
    started = true;
    // This recorder's revision: the server reads rage, clicks and form
    // completion from its own events (`oxy-rage`, `oxy-click`) from here on.
    custom("oxy-meta", { rev: 2 });
  } catch (e) {
    return;
  }

  try {
    watchNavigation();
    watchErrors();
    ctx.network.watch();
    ctx.clicks.watch();
    ctx.scroll.watch();
    ctx.marks.start();
  } catch (e) {
    /* the recording still plays without them */
  }

  ctx.transport.start();
  ctx.visibility.watch();
})();
