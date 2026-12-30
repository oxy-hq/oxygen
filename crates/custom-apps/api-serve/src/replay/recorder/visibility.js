// Part of the session recorder (`recorder.js`; assembled by `replay::script`):
// the page being hidden, shown again, or going away.
//
// `oxy-visibility` marks each change, so a session's length can leave out the
// time nobody could see the app, and Live can leave out a tab in the
// background: `hidden` when it goes (also at the start, for a page that loads
// in a background tab, and at `pagehide` for a page still on screen),
// `visible` with `hiddenMs` when it comes back, and `gone` with `hiddenMs`
// when a hidden page is unloaded or put in the back-forward cache. `gone` restarts the count, so a page restored from that
// cache reports the rest of the stretch on `visible`, and each hidden
// millisecond is counted once.
//
// A hidden tab may be closing: what the recorder holds goes at once, by
// keepalive. While it stays hidden the five-second flush rests.
function oxyReplayVisibility(ctx) {
  /** When the current hidden stretch (or its rest, after `gone`) began. */
  var hiddenSince = null;

  function hidden() {
    hiddenSince = Date.now();
    ctx.custom("oxy-visibility", { state: "hidden" });
    ctx.transport.pause(true);
  }

  /** How long since `hiddenSince`, and a new stretch from now. */
  function hiddenMs() {
    var ms = hiddenSince === null ? 0 : Math.max(0, Date.now() - hiddenSince);
    hiddenSince = Date.now();
    return ms;
  }

  function onChange() {
    if (document.visibilityState === "hidden") {
      // What fits goes by keepalive at once, this moment's events first of
      // all, and what does not goes the normal way, which a tab switch lets
      // finish. A page navigated away from fires `pagehide` before this, and
      // has no later chance.
      ctx.transport.lastWords(function () {
        if (hiddenSince === null) hidden();
        // A field still focused is where a person leaving the page left the form.
        ctx.marks.hidden();
        ctx.scroll.report();
      });
      ctx.transport.pump();
      return;
    }
    if (hiddenSince === null) return;
    ctx.custom("oxy-visibility", { state: "visible", hiddenMs: hiddenMs() });
    hiddenSince = null;
    ctx.transport.pause(false);
    ctx.marks.shown();
  }

  /** A page navigated away from fires this before `visibilitychange`, and a
   *  keepalive request sent from that later event does not always arrive
   *  (seen in 2 of 3 navigations): a page still on screen says `hidden` here,
   *  in the request that does. */
  function onPageHide() {
    ctx.transport.lastWords(function () {
      if (hiddenSince === null) hidden();
      else ctx.custom("oxy-visibility", { state: "gone", hiddenMs: hiddenMs() });
      ctx.marks.hidden();
      ctx.scroll.report();
    });
  }

  function watch() {
    if (document.visibilityState === "hidden") hidden();
    document.addEventListener("visibilitychange", onChange);
    window.addEventListener("pagehide", onPageHide);
  }

  return { watch: watch };
}
