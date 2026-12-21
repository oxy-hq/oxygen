// Part of the session recorder (`recorder.js`; assembled by `replay::script`):
// clicks and taps. Where each landed (`oxy-click`), which ones nothing
// answered (`oxy-dead-click`), and quick repeats nothing answered either
// (`oxy-rage`, once per burst).
//
// Only a person's clicks count: a click the page's own script dispatched is
// not recorded, and the click a label forwards to its control is the same tap.
// A keyboard click (Enter or Space, `detail` 0) has no pointer position, so it
// is placed at the control's centre and marked `kb: 1`. A click inside an
// element the recording leaves out (block, ignore) is not recorded at all.
//
// The page "answered" when the DOM changed (or a snapshot was taken, or the
// screen changed) or a request started after the click: a counter each, read
// at the click and again when it is judged.
function oxyReplayClicks(ctx) {
  var DEAD_MS = 1000;
  var RAGE_MS = 1000;
  var RAGE_PX = 32;
  var RAGE_N = 3;
  /** A label forwards a click to its control within the same task. */
  var ECHO_MS = 50;
  var QUIET_TAGS = { INPUT: 1, TEXTAREA: 1, SELECT: 1, OPTION: 1, LABEL: 1 };
  var cut = ctx.privacy.cut;

  // Anything the page did in answer: a DOM change, a snapshot, a navigation.
  // A counter, not a clock, so a change in the same millisecond still counts.
  var answers = 0;

  function isAnswer(event) {
    return event.type === 2 || event.type === 4 || (event.type === 3 && event.data && event.data.source === 0);
  }

  /** Answers so far, DOM and requests together. */
  function mark() {
    return answers + (ctx.network ? ctx.network.started() : 0);
  }

  // ── naming an element ─────────────────────────────────────────────────────

  /** An id a person would not recognise: a UUID, a long hex run, or a record
   *  number (four digits or more) inside an id. Each becomes `*`, so one
   *  control keeps one name across the records it is shown for. */
  var VOLATILE = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}|(?=[0-9a-f]*[0-9])[0-9a-f]{12,}|[0-9]{4,}/gi;
  /** React's `useId` (`:r1:`, `«r1»`, `_r_1_`): no name at all. */
  var MADE_UP_ID = /:r[0-9a-z]*:|«r[0-9a-z]*»|_r_[0-9a-z]+_/;

  function normalId(id) {
    if (!id || MADE_UP_ID.test(id)) return "";
    return cut(String(id).replace(VOLATILE, "*"), 40);
  }

  /** `tag#name` from the author's `data-oxy-click`, a test id or the id. */
  function idPart(el) {
    var name = el.getAttribute("data-oxy-click");
    name = name ? cut(name, 40) : normalId(el.getAttribute("data-testid")) || normalId(el.id);
    return name ? el.tagName.toLowerCase() + "#" + name : "";
  }

  /** `tag.class.class`: the tag and up to two classes. */
  function classPart(el) {
    var cls = (typeof el.className === "string" ? el.className : "").trim().split(/\s+/).filter(Boolean).slice(0, 2);
    return el.tagName.toLowerCase() + (cls.length ? "." + cls.join(".") : "");
  }

  /** `:nth-of-type(k)` among 2 to 16 siblings of its tag (keys of a keypad),
   *  else nothing. */
  function nthPart(el) {
    var parent = el.parentElement;
    if (!parent) return "";
    var like = Array.prototype.filter.call(parent.children, function (c) {
      return c.tagName === el.tagName;
    });
    if (like.length < 2 || like.length > 16) return "";
    return ":nth-of-type(" + (like.indexOf(el) + 1) + ")";
  }

  /** A short, stable name for a clicked element, for grouping clicks in a
   *  heatmap: for it and up to two ancestors, the first of the author's
   *  `data-oxy-click`, a test id or a normalised id, else tag, classes and
   *  place among like siblings. Never any text or text attribute. */
  function describe(el) {
    var parts = [];
    for (var depth = 0; el && el.nodeType === 1 && depth < 3; depth += 1, el = el.parentElement) {
      var named = idPart(el);
      if (named) {
        parts.unshift(named);
        break;
      }
      parts.unshift(classPart(el) + nthPart(el));
    }
    return cut(parts.join(">"), 160);
  }

  // ── placing a click ───────────────────────────────────────────────────────

  /** The nearest `position: fixed` or `sticky` ancestor of `el` below
   *  `stop`, as `{ el, fixed }`, or null. */
  function pinnedOf(el, stop) {
    for (var node = el; node && node !== stop && node !== document.body; node = node.parentElement) {
      var position = getComputedStyle(node).position;
      if (position === "fixed" || position === "sticky") return { el: node, fixed: position === "fixed" };
    }
    return null;
  }

  /** Where `el`'s top would be if it were not stuck: the bottom of the
   *  element before it, else its parent's top, in viewport coordinates. */
  function naturalTop(el) {
    var before = el.previousElementSibling;
    if (before) return before.getBoundingClientRect().bottom;
    return el.parentElement ? el.parentElement.getBoundingClientRect().top : el.getBoundingClientRect().top;
  }

  /** The click's viewport position: the pointer's, or a keyboard click's
   *  control centre. */
  function clientPoint(e, target) {
    if (e.detail !== 0) return { x: e.clientX, y: e.clientY };
    var box = target.getBoundingClientRect();
    return { x: box.left + box.width / 2, y: box.top + box.height / 2 };
  }

  /** Where the click goes on the page or in the region that scrolls. A stuck
   *  element is drawn where it sits in the flow; a fixed one on the viewport. */
  function placeClick(e, target) {
    var at = clientPoint(e, target);
    var scroller = ctx.scroll.scrollerOf(target);
    var pinned = pinnedOf(target, scroller);
    var doc = document.documentElement;
    if (pinned && pinned.fixed) {
      return { x: Math.round(at.x), y: Math.round(at.y), dw: window.innerWidth, dh: window.innerHeight, sc: "@viewport" };
    }
    if (pinned) at.y += naturalTop(pinned.el) - pinned.el.getBoundingClientRect().top;
    if (!scroller) {
      return { x: Math.round(at.x + window.scrollX), y: Math.round(at.y + window.scrollY), dw: doc.scrollWidth, dh: doc.scrollHeight };
    }
    // Inside the region that scrolls: its content box, scrolled.
    var box = scroller.getBoundingClientRect();
    return {
      x: Math.round(at.x - box.left + scroller.scrollLeft),
      y: Math.round(at.y - box.top + scroller.scrollTop),
      dw: scroller.scrollWidth,
      dh: scroller.scrollHeight,
      sc: ctx.scroll.selectorOf(scroller)
    };
  }

  // ── judging ───────────────────────────────────────────────────────────────

  /** Clicks whose second has not passed: `{ mark, frozen }`. */
  var pending = [];

  /** A new click: whatever answers follow it are its own, not an earlier
   *  click's. Each pending judgment keeps the count it had reached. */
  function freezePending() {
    var now = mark();
    pending.forEach(function (j) {
      if (j.frozen === null) j.frozen = now;
    });
  }

  /** A click nothing answered within a second (or before the next click) is
   *  dead. Judged here, where the whole second is seen; a chunk boundary
   *  would cut it. */
  function judgeDead(point) {
    var j = { mark: mark(), frozen: null };
    pending.push(j);
    setTimeout(function () {
      pending.splice(pending.indexOf(j), 1);
      var reached = j.frozen === null ? mark() : j.frozen;
      if (reached === j.mark) ctx.custom("oxy-dead-click", { path: point.path, el: point.el });
    }, DEAD_MS);
  }

  /** The current run of quick, close, unanswered clicks. */
  var run = null;

  /** Grow the run with this click, or start one; the third is rage. */
  function rageRun(e, point) {
    var now = Date.now();
    var close = run && now - run.at <= RAGE_MS && Math.hypot(e.clientX - run.x, e.clientY - run.y) <= RAGE_PX;
    var n = close && mark() === run.mark ? run.n + 1 : 1;
    run = { n: n, at: now, x: e.clientX, y: e.clientY, mark: mark() };
    if (n !== RAGE_N) return;
    var rage = { path: point.path, x: point.x, y: point.y, el: point.el, n: RAGE_N };
    if (point.sc) rage.sc = point.sc;
    ctx.custom("oxy-rage", rage);
  }

  /** A control that changes without the DOM changing (a field, a label):
   *  never dead, never rage. */
  function quiet(target) {
    return QUIET_TAGS[target.tagName] === 1 || !!target.closest("label");
  }

  /** A link the browser answers outside the page: a new tab, a download, a
   *  phone call or a message. */
  function answersElsewhere(target) {
    var link = target.closest("a[href]");
    if (!link) return false;
    return link.target === "_blank" || link.hasAttribute("download") || /^\s*(tel|mailto|sms):/i.test(link.getAttribute("href"));
  }

  // ── the listener ──────────────────────────────────────────────────────────

  /** The last label clicked: the click it forwards to its control follows. */
  var lastLabel = null;

  /** Is this the click a label just forwarded to its control? */
  function isLabelEcho(target) {
    var echo = lastLabel && lastLabel.control === target && Date.now() - lastLabel.at <= ECHO_MS;
    var label = target.closest("label");
    lastLabel = label && label.control && label.control !== target ? { control: label.control, at: Date.now() } : null;
    return !!echo;
  }

  /** The element a person clicked, or null when the click is not theirs to
   *  record: made by a script, on the survey card (a closed shadow root rrweb
   *  cannot see), inside a left-out element, or forwarded by a label. */
  function clickedElement(e) {
    if (!e.isTrusted) return null;
    var target = e.target && e.target.nodeType === 1 ? e.target : e.target && e.target.parentElement;
    if (!target || !target.closest) return null;
    if (target.closest("[data-oxy-survey]") || ctx.privacy.leftOut(target)) return null;
    return isLabelEcho(target) ? null : target;
  }

  function onClick(e) {
    var target = clickedElement(e);
    if (!target) return;
    freezePending();
    var point = placeClick(e, target);
    point.path = ctx.currentPath();
    point.vw = window.innerWidth;
    point.el = describe(target);
    if (e.detail === 0) point.kb = 1;
    ctx.custom("oxy-click", point);
    var judged = !quiet(target) && !answersElsewhere(target);
    if (judged && !point.kb) rageRun(e, point);
    else run = null;
    if (judged) judgeDead(point);
  }

  return {
    /** Every rrweb event passes here: a DOM change answers a click. */
    note: function (event) {
      if (isAnswer(event)) answers += 1;
    },
    /** The page answered without a DOM change (a navigation). */
    answer: function () {
      answers += 1;
    },
    watch: function () {
      document.addEventListener("click", onClick, true);
    },
    describe: describe
  };
}
