// The platform's session recorder, served after the vendored rrweb build as
// `<app-base>/__oxy/replay.js` (see `replay::script`). The injected runtime
// loads it only when the serving build turned `insights.replay` on and did
// not opt out of usage analytics.
//
// What it records, and what it never does:
//
//   - The page, as rrweb records it: a snapshot of the DOM, then every change,
//     scroll, click and tap. Every input VALUE is masked (passwords are never
//     captured at all). Text inside an element matching the app's `mask`
//     selectors, `[data-oxy-mask]` or `.oxy-mask` is replaced with `*`; an
//     element matching `block`, `[data-oxy-block]` or `.oxy-block` is left out
//     and plays back as an empty box of its size. The masking happens HERE, in
//     the browser, so masked text never leaves the device.
//   - Six events of its own, as rrweb custom events, so the player and the
//     session list can mark them: `oxy-nav` (a client-side route change),
//     `oxy-error` (an uncaught error's name and first 300 characters),
//     `oxy-network` (a request's method, path WITHOUT its query, status and
//     duration; never a header or a body), `oxy-click` (where a click or tap
//     landed on the page), `oxy-scroll` (how far down a screen the person
//     got) and `oxy-dead-click` (a click nothing answered within a second).
//   - Three more for the console's filters and form analytics: `oxy-tags`
//     (what the app said about the session through `window.oxyReplay.tag`),
//     `oxy-field` (a form field focused, then left: its name, the time spent
//     and WHETHER it held something, never what) and `oxy-form` (a form
//     submitted).
//
// Every event that names a screen names it the way the server stores it
// (`replay::screens`): the path under the app's base, its query dropped except
// the parameters the build lists in `insights.screenParams`. The survey widget
// (`widget.js`) carries the same rule.
//
// Failure is silent by design: the recorder must never break, slow down or
// surface in the app it records. Every entry point is wrapped, rrweb's own
// errors are swallowed by `errorHandler`, and a send that fails is dropped.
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
  var ENDPOINT = base + "__oxy/replay";
  /** How often a chunk is sent. Also the live view's latency. */
  var FLUSH_MS = 5000;
  /** Mirrors the server's chunk cap: two hours at FLUSH_MS. */
  var MAX_SEQ = 1440;
  /** Events held before a chunk goes early (a burst of DOM changes). */
  var MAX_BUFFER = 1500;
  /** The server refuses a body over 1 MiB as sent and 8 MiB inflated, both
   *  in bytes (UTF-8), so chunks are measured in bytes, not characters. */
  var MAX_SENT_BYTES = 1000 * 1024;
  var MAX_RAW_BYTES = 8000 * 1024;
  /** keepalive requests stop near 64 KiB, all of a page's together. */
  var MAX_UNLOAD_BYTES = 60 * 1024;

  var rid = newId();
  window.__OXY_REPLAY__.rid = rid;
  var seq = 0;
  var buffer = [];
  /** Event lists waiting to be sent, in order, one chunk each. */
  var queue = [];
  /** The chunk being compressed, `{ json, size, seq, sent }`, or null. Its
   *  `seq` is reserved when compression starts, so a page that hides or goes
   *  away meanwhile can still send it (uncompressed, keepalive) and number
   *  what follows it. The next chunk waits for it, so chunks keep their order. */
  var inflight = null;
  var started = false;
  var stopped = false;
  var stopRecorder = null;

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

  /** Keep only selectors this browser can parse: one bad selector would
   *  otherwise throw on every node rrweb tests it against. */
  function selectorList(list, extra) {
    var ok = [extra];
    (list || []).forEach(function (s) {
      try {
        document.querySelector(s);
        ok.push(s);
      } catch (e) {
        /* dropped */
      }
    });
    return ok.join(",");
  }

  /** Query parameters that are part of a screen (`insights.screenParams`). */
  function screenParams() {
    return (app.insights.screenParams || []).filter(function (k) {
      return typeof k === "string" && /^[A-Za-z0-9_.-]{1,40}$/.test(k);
    });
  }

  /** The screen the page is on: its path under the base, and the build's screen
   *  parameters in the build's order, encoded as a form. A parameter that would
   *  take the screen past 256 characters is left out, as the server does. */
  function currentPath() {
    var p = location.pathname || "/";
    if (base !== "/" && p.indexOf(base) === 0) p = "/" + p.slice(base.length);
    p = p.slice(0, 256);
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
    if (!started || stopped) return;
    try {
      record.addCustomEvent(tag, payload);
    } catch (e) {
      /* not recording yet */
    }
  }

  // ── sending ───────────────────────────────────────────────────────────────

  /** Bytes of keepalive requests still in flight. The browser refuses a
   *  keepalive request once the page's in-flight ones pass 64 KiB together,
   *  and a closing tab sends from both `visibilitychange` and `pagehide`, so
   *  each starts from what the other left. */
  var keepaliveBytes = 0;

  function post(payload, gzipped, unloading) {
    var headers = { "content-type": "application/json" };
    if (gzipped) headers["content-encoding"] = "gzip";
    var held = unloading ? bytesOf(payload) : 0;
    keepaliveBytes += held;
    var done = function () {
      keepaliveBytes -= held;
    };
    try {
      fetch(ENDPOINT, {
        method: "POST",
        headers: headers,
        body: payload,
        credentials: "same-origin",
        keepalive: !!unloading
      }).then(
        function (res) {
          done();
          // 413 or 400 means this page produces chunks the server will never
          // take; recording on would only spend the device's battery.
          if (res.status === 413 || res.status === 400) stop();
        },
        done
      );
    } catch (e) {
      done();
    }
  }

  function bytesOf(text) {
    return new Blob([text]).size;
  }

  function chunkJson(events, n) {
    return JSON.stringify({ v: 1, rid: rid, seq: n, b: app.buildId || "", events: events });
  }

  /** The body to send for `json` (`size` bytes): gzipped where the browser
   *  can, else as it is. */
  function compress(json, size) {
    if (typeof CompressionStream === "undefined") {
      return Promise.resolve({ body: json, gzipped: false, size: size });
    }
    try {
      var stream = new Blob([json]).stream().pipeThrough(new CompressionStream("gzip"));
      return new Response(stream).arrayBuffer().then(function (gz) {
        return { body: gz, gzipped: true, size: gz.byteLength };
      });
    } catch (e) {
      return Promise.resolve({ body: json, gzipped: false, size: size });
    }
  }

  /** Put `events` back at the head of the queue as two chunks, because one
   *  was too large to send. A single event that is (a huge first snapshot)
   *  stops the recording: nothing after it could play back. */
  function splitBack(events) {
    if (events.length === 1) {
      stop();
      return;
    }
    var half = Math.ceil(events.length / 2);
    queue.unshift(events.slice(0, half), events.slice(half));
  }

  /** Send the queue's head, then the next: one chunk at a time, each split
   *  until it fits what the server takes. */
  function pump() {
    if (inflight || stopped || !queue.length) return;
    if (seq > MAX_SEQ) {
      stop();
      return;
    }
    var events = queue.shift();
    var json = chunkJson(events, seq);
    var size = bytesOf(json);
    var limit = typeof CompressionStream === "undefined" ? MAX_SENT_BYTES : MAX_RAW_BYTES;
    if (size > limit) {
      splitBack(events);
      pump();
      return;
    }
    var chunk = { json: json, size: size, seq: seq, sent: false };
    inflight = chunk;
    seq += 1;
    compress(json, size).then(
      function (out) {
        settle(chunk, events, out.size <= MAX_SENT_BYTES ? out : null);
      },
      function () {
        settle(chunk, events, size <= MAX_SENT_BYTES ? { body: json, gzipped: false } : null);
      }
    );
  }

  /** The chunk in flight is compressed: send `out`, or, when it is still too
   *  large, give its `seq` back (if nothing took a later one) and split it. A
   *  chunk the page already sent while hiding is sent again only compressed
   *  and harmlessly: the same `seq` overwrites the same key. */
  function settle(chunk, events, out) {
    inflight = null;
    if (stopped) return;
    if (out) {
      post(out.body, out.gzipped, false);
    } else if (!chunk.sent) {
      if (seq === chunk.seq + 1) seq = chunk.seq;
      splitBack(events);
    }
    pump();
  }

  /** Queue what was recorded since the last flush, and send it. */
  function flush() {
    if (!buffer.length || stopped) return;
    queue.push(buffer);
    buffer = [];
    pump();
  }

  /** Send the chunk in flight by keepalive when it fits `room`: the room
   *  left, or -1 when it does not fit (what follows it waits for it). */
  function sendInflight(room) {
    if (!inflight || inflight.sent) return room;
    if (inflight.size > room) return -1;
    post(inflight.json, false, true);
    inflight.sent = true;
    return room - inflight.size;
  }

  /** The page is hidden or going away, and a closing tab fires both before it
   *  is gone: no time to compress or to wait. The chunk in flight and what is
   *  queued go now as keepalive requests, in order, while they fit the 60 KiB
   *  all of the page's keepalive requests share (`keepaliveBytes`); the rest
   *  stays queued for the normal path, which still runs for a tab that was
   *  only switched away from (or comes back from the back-forward cache). */
  function flushUnloading() {
    if (stopped) return;
    var room = sendInflight(MAX_UNLOAD_BYTES - keepaliveBytes);
    if (room < 0) return;
    if (buffer.length) {
      queue.push(buffer);
      buffer = [];
    }
    while (queue.length && seq <= MAX_SEQ) {
      var json = chunkJson(queue[0], seq);
      var size = bytesOf(json);
      if (size > room) return;
      queue.shift();
      post(json, false, true);
      seq += 1;
      room -= size;
    }
  }

  function stop() {
    if (stopped) return;
    stopped = true;
    try {
      if (stopRecorder) stopRecorder();
    } catch (e) {
      /* already stopped */
    }
    buffer = [];
    queue = [];
  }

  // ── what the page did, beyond the DOM ─────────────────────────────────────

  // ── where a page scrolls ──────────────────────────────────────────────────
  //
  // Not always the document. An app inside the SDK shell scrolls
  // `.oxy-shell__main` while <html> and <body> stay the height of the window,
  // so page coordinates would put every click on the first screen and every
  // visit at 100 % depth. Clicks are therefore placed inside their nearest
  // scrolling ancestor (named in `sc`, a selector the console can find in the
  // replay), and scroll depth follows whichever large region actually scrolls.

  /** Does `el` scroll its own content vertically? */
  function scrolls(el) {
    if (!el || el.nodeType !== 1 || el.scrollHeight <= el.clientHeight + 2) return false;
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
    return parts.join(" > ").slice(0, 300);
  }

  // How far down the current screen the person got, as a share of the height
  // of what scrolls (the document, or the region that scrolled). Reported when
  // the screen changes and when the page is hidden.
  var scrollPath = currentPath();
  var maxDepth = 0;
  var scrollHeightSeen = 0;
  var scrollPending = null;
  // Whether this screen's visit is already reported, with nothing scrolled
  // since. A closing tab fires `visibilitychange` and then `pagehide`: the
  // second must not count the visit again at wherever the view sat by then.
  var scrollReported = false;

  function measureScroll(target) {
    scrollPending = null;
    var depth;
    var height;
    if (target && target.nodeType === 1) {
      // A region counts only when it is most of the window: a scrolling list in
      // a card is not "how far down the screen" anyone got.
      if (target.clientHeight < window.innerHeight * 0.5) return;
      height = Math.max(target.scrollHeight, 1);
      depth = (target.scrollTop + target.clientHeight) / height;
    } else {
      var doc = document.documentElement;
      height = Math.max(doc.scrollHeight, 1);
      depth = (window.scrollY + window.innerHeight) / height;
    }
    depth = Math.min(1, depth);
    if (depth > maxDepth) {
      maxDepth = depth;
      scrollHeightSeen = height;
    }
  }

  function reportScroll() {
    if (!maxDepth && !scrollReported) measureScroll(null);
    if (maxDepth > 0) {
      custom("oxy-scroll", {
        path: scrollPath,
        depth: Math.round(maxDepth * 100),
        vw: window.innerWidth,
        dh: scrollHeightSeen || document.documentElement.scrollHeight
      });
    }
    var next = currentPath();
    scrollReported = next === scrollPath;
    scrollPath = next;
    maxDepth = 0;
    scrollHeightSeen = 0;
  }

  function watchScroll() {
    // Capture: a region's scroll event does not bubble, but it does pass the
    // document on its way down.
    document.addEventListener(
      "scroll",
      function (e) {
        if (scrollPending) return;
        var target = e.target === document ? null : e.target;
        scrollPending = requestAnimationFrame(function () {
          measureScroll(target);
        });
      },
      { passive: true, capture: true }
    );
  }

  function watchNavigation() {
    var last = currentPath();
    var changed = function () {
      var now = currentPath();
      if (now !== last) {
        answers += 1;
        reportScroll();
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
        name: String(name || "Error").slice(0, 80),
        message: String(message || "").slice(0, 300),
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

  /** A request URL as the recorder keeps it: path only for this origin, host
   *  and path for another, never the query string. */
  function requestPath(url) {
    try {
      var u = new URL(url, location.href);
      var path = u.pathname.slice(0, 200);
      return u.origin === location.origin ? path : u.host + path;
    } catch (e) {
      return "";
    }
  }

  function isOwn(path) {
    return path.indexOf("/__oxy/") !== -1;
  }

  function watchNetwork() {
    if (typeof window.fetch === "function") {
      var originalFetch = window.fetch;
      window.fetch = function (input, init) {
        var started = Date.now();
        var url = typeof input === "string" ? input : input && input.url;
        var method = String((init && init.method) || (input && input.method) || "GET").toUpperCase();
        var path = requestPath(url || "");
        var result = originalFetch.apply(this, arguments);
        if (!path || isOwn(path)) return result;
        result.then(
          function (res) {
            custom("oxy-network", { method: method, path: path, status: res.status, ms: Date.now() - started });
          },
          function () {
            custom("oxy-network", { method: method, path: path, status: 0, ms: Date.now() - started });
          }
        );
        return result;
      };
    }
    var proto = window.XMLHttpRequest && XMLHttpRequest.prototype;
    if (!proto) return;
    var open = proto.open;
    var send = proto.send;
    proto.open = function (method, url) {
      try {
        this.__oxyReq = { method: String(method || "GET").toUpperCase(), path: requestPath(url) };
      } catch (e) {
        /* untracked */
      }
      return open.apply(this, arguments);
    };
    proto.send = function () {
      var req = this.__oxyReq;
      if (req && req.path && !isOwn(req.path)) {
        var started = Date.now();
        this.addEventListener("loadend", function () {
          custom("oxy-network", { method: req.method, path: req.path, status: this.status, ms: Date.now() - started });
        });
      }
      return send.apply(this, arguments);
    };
  }

  /** A short, stable name for a clicked element, for grouping clicks in a
   *  heatmap: its tag, id or test id, and up to two classes, for it and two
   *  ancestors. Never its text. */
  function describe(el) {
    var parts = [];
    for (var depth = 0; el && el.nodeType === 1 && depth < 3; depth += 1, el = el.parentElement) {
      var name = el.tagName.toLowerCase();
      var id = el.getAttribute("data-testid") || el.id;
      if (id) {
        parts.unshift(name + "#" + String(id).slice(0, 40));
        break;
      }
      var cls = (typeof el.className === "string" ? el.className : "").trim().split(/\s+/).filter(Boolean).slice(0, 2);
      parts.unshift(cls.length ? name + "." + cls.join(".") : name);
    }
    return parts.join(">").slice(0, 160);
  }

  // Anything the page did in answer: a DOM change, a snapshot, a navigation.
  // A counter, not a clock, so a change in the same millisecond still counts.
  var answers = 0;
  var QUIET_TAGS = { INPUT: 1, TEXTAREA: 1, SELECT: 1, OPTION: 1, LABEL: 1 };

  function isAnswer(event) {
    return event.type === 2 || event.type === 4 || (event.type === 3 && event.data && event.data.source === 0);
  }

  /** A click nothing answered within a second is dead. Judged here, where the
   *  whole second after the click is seen; a chunk boundary would cut it. */
  function watchDeadClick(target) {
    if (QUIET_TAGS[target.tagName]) return;
    var before = answers;
    var path = currentPath();
    var el = describe(target);
    setTimeout(function () {
      if (answers === before) custom("oxy-dead-click", { path: path, el: el });
    }, 1000);
  }

  function watchClicks() {
    document.addEventListener(
      "click",
      function (e) {
        var target = e.target && e.target.nodeType === 1 ? e.target : e.target && e.target.parentElement;
        if (!target) return;
        // The platform's own survey card is not the app: a click on it is
        // neither a heatmap point nor a dead click (its closed shadow root is
        // invisible to rrweb, so every answer there would read as "dead").
        if (target.closest && target.closest("[data-oxy-survey]")) return;
        var doc = document.documentElement;
        var scroller = scrollerOf(target);
        var point = {
          path: currentPath(),
          x: Math.round(e.pageX),
          y: Math.round(e.pageY),
          vw: window.innerWidth,
          dw: doc.scrollWidth,
          dh: doc.scrollHeight,
          el: describe(target)
        };
        if (scroller) {
          // Inside the region that scrolls: its content box, scrolled.
          var box = scroller.getBoundingClientRect();
          point.x = Math.round(e.clientX - box.left + scroller.scrollLeft);
          point.y = Math.round(e.clientY - box.top + scroller.scrollTop);
          point.dw = scroller.scrollWidth;
          point.dh = scroller.scrollHeight;
          point.sc = selectorOf(scroller);
        }
        custom("oxy-click", point);
        watchDeadClick(target);
      },
      true
    );
  }

  // ── what the app says about the session, and how its forms are used ──────

  /** The tags API and form watching, with their state kept out of the
   *  recorder's own scope. `start` exposes `window.oxyReplay` and listens. */
  function marksRecorder() {
    var tags = {};
    var TAG_KEY = /^[A-Za-z0-9_.:-]{1,40}$/;

    /** `window.oxyReplay.tag({ store: "7", role: "manager" })`: tags the session,
     *  so the console can narrow its list to it. A value is text, a number or a
     *  boolean, cut at 100 characters; 20 tags at most; the same value twice is
     *  sent once. */
    function tag(more) {
      if (!more || typeof more !== "object") return;
      var changed = false;
      Object.keys(more).forEach(function (key) {
        var kind = typeof more[key];
        if (!TAG_KEY.test(key) || (kind !== "string" && kind !== "number" && kind !== "boolean")) return;
        var value = String(more[key]).trim().slice(0, 100);
        var room = key in tags || Object.keys(tags).length < 20;
        if (!value || tags[key] === value || !room) return;
        tags[key] = value;
        changed = true;
      });
      if (changed) custom("oxy-tags", { tags: tags });
    }

    var FIELD_TAGS = { INPUT: 1, TEXTAREA: 1, SELECT: 1 };
    var SKIPPED_TYPES = { hidden: 1, submit: 1, button: 1, reset: 1, image: 1, file: 1 };
    /** The field being filled in: `{ el, since }`, or null. */
    var focused = null;

    function isField(el) {
      if (!el || !el.tagName) return false;
      if (!FIELD_TAGS[el.tagName] && !el.isContentEditable) return false;
      if (SKIPPED_TYPES[el.type]) return false;
      return !el.closest(".oxy-ignore,.oxy-block,[data-oxy-block]");
    }

    /** An id a library made up, not one anyone wrote: React's `useId`
     *  (`:r1:`, `«r1»`, `_r_1_` across versions, alone or inside a library's
     *  own id). It names nothing a person would recognise, and changes with the
     *  render order. */
    var MADE_UP_ID = /:r[0-9a-z]*:|«r[0-9a-z]*»|_r_[0-9a-z]+_/;

    function labelOf(el) {
      return el.labels && el.labels[0] ? el.labels[0].textContent : "";
    }

    /** The element's id, unless a library made it up. */
    function ownId(el) {
      return MADE_UP_ID.test(el.id || "") ? "" : el.id;
    }

    /** What to call a field or form: the author's `data-oxy-*` name, else what
     *  the markup already calls it, the words a person sees before an id.
     *  Never its value. */
    function nameOf(el, attr) {
      var names = [el.getAttribute(attr), el.getAttribute("data-testid"), el.getAttribute("name"), el.getAttribute("aria-label"), labelOf(el), ownId(el), el.getAttribute("placeholder")];
      for (var i = 0; i < names.length; i++) {
        var name = (names[i] || "").replace(/\s+/g, " ").trim();
        if (name) return name.slice(0, 80);
      }
      return el.tagName.toLowerCase() + (el.type ? ":" + el.type : "");
    }

    function formOf(el) {
      var form = el.form || (el.closest && el.closest("form"));
      return form ? nameOf(form, "data-oxy-form") : "";
    }

    function holds(el) {
      if (el.type === "checkbox" || el.type === "radio") return !!el.checked;
      if (el.isContentEditable) return !!(el.textContent || "").trim();
      return !!String(el.value || "").length;
    }

    function leaveField() {
      if (!focused) return;
      var el = focused.el;
      custom("oxy-field", { path: currentPath(), form: formOf(el), field: nameOf(el, "data-oxy-field"), ms: Date.now() - focused.since, filled: holds(el) });
      focused = null;
    }

    function watchForms() {
      document.addEventListener("focusin", function (e) {
        if (focused && focused.el !== e.target) leaveField();
        if (isField(e.target)) focused = { el: e.target, since: Date.now() };
      }, true);
      document.addEventListener("focusout", function (e) {
        if (focused && focused.el === e.target) leaveField();
      }, true);
      document.addEventListener("submit", function (e) {
        leaveField();
        custom("oxy-form", { path: currentPath(), form: e.target && e.target.tagName ? nameOf(e.target, "data-oxy-form") : "" });
      }, true);
    }

    function start() {
      watchForms();
      // Tags the app set before the recorder loaded wait in `pending`.
      var api = window.oxyReplay || {};
      window.oxyReplay = { tag: tag };
      if (api.pending) tag(api.pending);
    }

    return { start: start, leaveField: leaveField };
  }

  var marks = marksRecorder();

  // ── start ─────────────────────────────────────────────────────────────────

  try {
    stopRecorder = record({
      emit: function (event) {
        if (stopped) return;
        if (isAnswer(event)) answers += 1;
        buffer.push(event);
        if (buffer.length >= MAX_BUFFER) flush();
      },
      maskAllInputs: true,
      maskTextClass: "oxy-mask",
      maskTextSelector: selectorList(app.insights.mask, "[data-oxy-mask]"),
      blockClass: "oxy-block",
      blockSelector: selectorList(app.insights.block, "[data-oxy-block]"),
      ignoreClass: "oxy-ignore",
      recordCanvas: false,
      collectFonts: false,
      inlineImages: false,
      slimDOMOptions: "all",
      sampling: { mousemove: 100, scroll: 150, media: 800, input: "last" },
      errorHandler: function () {
        return true;
      }
    });
    started = true;
  } catch (e) {
    return;
  }

  try {
    watchNavigation();
    watchErrors();
    watchNetwork();
    watchClicks();
    watchScroll();
    marks.start();
  } catch (e) {
    /* the recording still plays without them */
  }

  setInterval(flush, FLUSH_MS);
  document.addEventListener("visibilitychange", function () {
    if (document.visibilityState !== "hidden") return;
    // A field still focused is where a person leaving the page left the form.
    marks.leaveField();
    reportScroll();
    // A hidden tab may be closing: what fits goes by keepalive at once, and
    // what does not goes the normal way, which a tab switch lets finish.
    flushUnloading();
    pump();
  });
  window.addEventListener("pagehide", function () {
    marks.leaveField();
    reportScroll();
    flushUnloading();
  });
})();
