// Part of the session recorder (`recorder.js`; assembled by `replay::script`):
// what the app says about the session (`oxy-tags`), and how its forms are used
// (`oxy-field`, `oxy-form`). `start` exposes `window.oxyReplay` and listens.
//
// A field visit is one focus: `oxy-field` says how long, and WHETHER the field
// held something, never what. A visit the page being hidden interrupts (the
// phone locked, the tab switched) is sent at the hide and continues, when the
// person comes back to the same field, as a second `oxy-field` with `cont: 1`:
// one visit, two segments, the last of which says whether it was left blank.
//
// A form is finished when it is submitted, or when the app says so with
// `window.oxyReplay.formDone(name?)` (`oxy-form` `done: 1`): most app screens
// save without a `<form>` submit.
//
// Names are never typed or masked text: a label's text leaves out the field
// inside it and anything masked, and a field inside a masked element is named
// only by its `data-oxy-field`, test id, `name` or id. A field in an element
// the recording leaves out is not watched at all.
function oxyReplayMarks(ctx) {
  var cut = ctx.privacy.cut;
  var tags = {};
  var TAG_KEY = /^[A-Za-z0-9_.:-]{1,40}$/;

  /** `window.oxyReplay.tag({ store: "7", role: "manager" })`: tags the session,
   *  so the console can narrow its list to it. A value is text, a number or a
   *  boolean, cut at 100 characters; 20 tags at most; the same value twice is
   *  sent once. Each event carries a copy: a later tag must not rewrite it. */
  function tag(more) {
    if (!more || typeof more !== "object") return;
    var changed = false;
    Object.keys(more).forEach(function (key) {
      var kind = typeof more[key];
      if (!TAG_KEY.test(key) || (kind !== "string" && kind !== "number" && kind !== "boolean")) return;
      var value = cut(String(more[key]).trim(), 100);
      var room = key in tags || Object.keys(tags).length < 20;
      if (!value || tags[key] === value || !room) return;
      tags[key] = value;
      changed = true;
    });
    if (changed) ctx.custom("oxy-tags", { tags: Object.assign({}, tags) });
  }

  var FIELD_TAGS = { INPUT: 1, TEXTAREA: 1, SELECT: 1 };
  var SKIPPED_TYPES = { hidden: 1, submit: 1, button: 1, reset: 1, image: 1, file: 1 };
  /** The field being filled in: `{ el, since, cont, paused }`, or null.
   *  `paused`: the page was hidden and this segment is already sent. */
  var focused = null;

  function isField(el) {
    if (!el || !el.tagName) return false;
    if (!FIELD_TAGS[el.tagName] && !el.isContentEditable) return false;
    if (SKIPPED_TYPES[el.type]) return false;
    return !ctx.privacy.leftOut(el);
  }

  /** An id a library made up, not one anyone wrote: React's `useId`
   *  (`:r1:`, `«r1»`, `_r_1_` across versions, alone or inside a library's
   *  own id). It names nothing a person would recognise, and changes with the
   *  render order. */
  var MADE_UP_ID = /:r[0-9a-z]*:|«r[0-9a-z]*»|_r_[0-9a-z]+_/;

  /** The text a person reads in `el`'s label: not the field inside it (a
   *  textarea's text is what was typed), not other fields, not masked text. */
  function labelOf(el) {
    var label = el.labels && el.labels[0];
    if (!label) return "";
    var text = "";
    var walker = document.createTreeWalker(label, NodeFilter.SHOW_TEXT);
    for (var node = walker.nextNode(); node; node = walker.nextNode()) {
      var parent = node.parentElement;
      if (el.contains(node) || ctx.privacy.masked(parent) || parent.closest("textarea,select")) continue;
      text += node.nodeValue + " ";
    }
    return text;
  }

  /** The element's id, unless a library made it up. */
  function ownId(el) {
    return MADE_UP_ID.test(el.id || "") ? "" : el.id;
  }

  /** What to call a field or form: the author's `data-oxy-*` name, else what
   *  the markup already calls it, the words a person sees before an id. Inside
   *  a masked element, only the markup's own names. Never its value. */
  function nameOf(el, attr) {
    var names = [el.getAttribute(attr), el.getAttribute("data-testid"), el.getAttribute("name")];
    if (ctx.privacy.masked(el)) names.push(ownId(el));
    else names.push(el.getAttribute("aria-label"), labelOf(el), ownId(el), el.getAttribute("placeholder"));
    for (var i = 0; i < names.length; i++) {
      var name = (names[i] || "").replace(/\s+/g, " ").trim();
      if (name) return cut(name, 80);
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

  /** Send the open segment of the visit to `focused`. */
  function sendSegment() {
    var el = focused.el;
    var field = { path: ctx.currentPath(), form: formOf(el), field: nameOf(el, "data-oxy-field"), ms: Date.now() - focused.since, filled: holds(el) };
    if (focused.cont) field.cont = 1;
    ctx.custom("oxy-field", field);
  }

  /** The visit is over: send what is not sent yet. */
  function leaveField() {
    if (!focused) return;
    if (!focused.paused) sendSegment();
    focused = null;
  }

  /** The page is hidden (or going away): send the segment so far, and keep
   *  the visit open for the person's return. */
  function hidden() {
    if (!focused || focused.paused) return;
    sendSegment();
    focused.paused = true;
  }

  /** The person is back on `el`: the interrupted visit continues. */
  function resume(el) {
    if (!focused || !focused.paused) return;
    if (focused.el !== el) return leaveField();
    focused = { el: el, since: Date.now(), cont: 1, paused: false };
  }

  /** A focus that leaves with nowhere to go while the page is hidden or the
   *  window has lost focus is the page going away, not the person leaving. */
  function interrupted(e) {
    return !e.relatedTarget && (document.visibilityState === "hidden" || !document.hasFocus());
  }

  function onFocusIn(e) {
    if (focused && focused.el === e.target) return resume(e.target);
    leaveField();
    if (isField(e.target)) focused = { el: e.target, since: Date.now(), cont: 0, paused: false };
  }

  function onFocusOut(e) {
    if (!focused || focused.el !== e.target) return;
    if (interrupted(e)) hidden();
    else leaveField();
  }

  /** `window.oxyReplay.formDone("waste-entry")`: the app saved a form that
   *  has no `<form>` submit. The name defaults to the form around the field
   *  last filled in, if any. */
  function formDone(name) {
    var form = typeof name === "string" && name.trim() ? cut(name.trim(), 80) : focused ? formOf(focused.el) : "";
    leaveField();
    ctx.custom("oxy-form", { path: ctx.currentPath(), form: form, done: 1 });
  }

  function onSubmit(e) {
    leaveField();
    ctx.custom("oxy-form", { path: ctx.currentPath(), form: e.target && e.target.tagName ? nameOf(e.target, "data-oxy-form") : "" });
  }

  function start() {
    document.addEventListener("focusin", onFocusIn, true);
    document.addEventListener("focusout", onFocusOut, true);
    document.addEventListener("submit", onSubmit, true);
    // Tags the app set before the recorder loaded wait in `pending`.
    var api = window.oxyReplay || {};
    window.oxyReplay = { tag: tag, formDone: formDone };
    if (api.pending) tag(api.pending);
  }

  return {
    start: start,
    leaveField: leaveField,
    hidden: hidden,
    /** The page is visible again: the field still focused continues. */
    shown: function () {
      if (focused) resume(document.activeElement);
    }
  };
}
