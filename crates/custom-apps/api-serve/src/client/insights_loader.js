// Loads the platform's session recorder (`__oxy/replay.js`) and survey widget
// (`__oxy/survey.js`) for a build whose `oxy-app.json` turned them on.
//
// Its own script, injected after the runtime only into such a build's pages
// (`rewrite::inject_app_config`), so an app that never asked for insights
// ships none of it. The server has already applied the opt-outs: `replay` is
// present only when the build did not also set `analytics: false`.
//
// Loaded after `load`, so neither competes with the app for the first paint,
// and not while the page is a prerender nobody has shown.
(function () {
  "use strict";
  var app = window.__OXY_APP__;
  var insights = app && app.insights;
  if (!insights) return;
  var base = app.basePath || "/";

  function add(path) {
    var script = document.createElement("script");
    script.src = base + path;
    script.async = true;
    (document.head || document.documentElement).appendChild(script);
  }

  function start() {
    if (document.prerendering) {
      document.addEventListener("prerenderingchange", start, { once: true });
      return;
    }
    if (insights.replay) add("__oxy/replay.js");
    if (insights.surveys && insights.surveys.length) add("__oxy/survey.js");
  }

  if (document.readyState === "complete") start();
  else window.addEventListener("load", start);
})();
