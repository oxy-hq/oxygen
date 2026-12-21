// The platform's in-app survey, served as `<app-base>/__oxy/survey.js` (see
// `surveys::script`). The injected runtime loads it only when the serving
// build declares `insights.surveys` in its `oxy-app.json`.
//
// A survey shows when its trigger matches — a screen (`trigger.screen`, a path
// prefix) after `trigger.delaySeconds` on that screen — or when the app asks
// for it by id:
// `window.oxySurvey.show("checklist-ease")`. It shows at most once per person
// per survey unless `once` is false (remembered in this browser), and only on a
// share of visits when `sample` is below 1. One survey at a time.
//
// `window.oxySurvey.open(id)` is the person asking — the SDK shell's "Send
// feedback" entry for the survey marked `menu` — so it shows every time,
// whatever `once` and `sample` say.
//
// A screen is what the recorder calls one (`replay/recorder.js`,
// `replay::screens`): the path under the app's base (or under `/a/<slug>/` on
// an org subdomain), plus the query parameters the build lists in
// `insights.screenParams`, so an app that routes by `?module=` can aim a
// survey at `/?module=tasks`. The delay counts from
// arriving on the screen: an app rewriting its URL without changing screen
// (a filter, a scroll position) does not start it again.
//
// It draws inside a closed Shadow DOM, so the app's CSS cannot reach it and its
// CSS cannot reach the app. Answers go to `__oxy/survey` with the page's
// recording id when session replay is on, so an answer opens the session it
// came from. Failure is silent: a survey must never break the app.
(function () {
  "use strict";

  var app = window.__OXY_APP__;
  var surveys = app && app.insights && app.insights.surveys;
  if (!surveys || !surveys.length || window.oxySurvey) return;

  var base = app.basePath || "/";
  /** The prefix an org subdomain serves this app under (`/a/<slug>/`). */
  var orgBase = app.slug ? "/a/" + app.slug + "/" : null;
  var ENDPOINT = base + "__oxy/survey";
  var STORE_KEY = "oxy-survey:" + (app.appId || "") + ":";
  var open = null;

  function seen(id) {
    try {
      return localStorage.getItem(STORE_KEY + id) === "1";
    } catch (e) {
      return false;
    }
  }

  function markSeen(id) {
    try {
      localStorage.setItem(STORE_KEY + id, "1");
    } catch (e) {
      /* private mode: may ask again */
    }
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

  /** The screen the page is on, by the recorder's rule (kept in step with
   *  `currentPath` in `replay/recorder.js`). */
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

  function byId(id) {
    for (var i = 0; i < surveys.length; i += 1) if (surveys[i].id === id) return surveys[i];
    return null;
  }

  function send(survey, answers, dismissed) {
    var replay = window.__OXY_REPLAY__;
    var body = JSON.stringify({
      v: 1,
      survey: survey.id,
      answers: answers,
      dismissed: !!dismissed,
      path: currentPath(),
      rid: replay && replay.rid ? replay.rid : ""
    });
    try {
      fetch(ENDPOINT, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: body,
        credentials: "same-origin",
        keepalive: true
      }).catch(function () {});
    } catch (e) {
      /* dropped */
    }
  }

  // ── drawing ───────────────────────────────────────────────────────────────

  var CSS =
    ":host{all:initial}" +
    ".card{position:fixed;right:16px;bottom:16px;z-index:2147483000;width:min(360px,calc(100vw - 32px));" +
    "box-sizing:border-box;padding:16px;border-radius:12px;font:14px/1.45 system-ui,-apple-system,'Segoe UI',sans-serif;" +
    "background:#fff;color:#161a22;border:1px solid #dde1e8;box-shadow:0 8px 28px rgba(0,0,0,.16)}" +
    "@media (prefers-color-scheme:dark){.card{background:#191d25;color:#e8ebf1;border-color:#2c323d}}" +
    ".card.dark{background:#191d25;color:#e8ebf1;border-color:#2c323d}" +
    ".card.light{background:#fff;color:#161a22;border-color:#dde1e8}" +
    ".prompt{font-weight:600;margin:0 28px 12px 0}" +
    ".close{position:absolute;top:10px;right:10px;border:0;background:none;color:inherit;opacity:.6;font-size:18px;cursor:pointer;padding:4px 8px}" +
    ".row{display:flex;flex-wrap:wrap;gap:6px}" +
    ".pick{min-width:36px;padding:8px 10px;border-radius:8px;border:1px solid currentColor;background:none;color:inherit;cursor:pointer;font:inherit;opacity:.85}" +
    ".pick:hover,.pick:focus-visible{opacity:1;outline:2px solid #2f5bd3;outline-offset:1px}" +
    ".scale{display:flex;justify-content:space-between;font-size:12px;opacity:.65;margin-top:6px}" +
    "textarea{width:100%;box-sizing:border-box;min-height:72px;padding:8px;border-radius:8px;border:1px solid #9aa3b2;" +
    "background:transparent;color:inherit;font:inherit;resize:vertical}" +
    ".actions{display:flex;justify-content:flex-end;gap:8px;margin-top:10px}" +
    ".send{padding:8px 14px;border-radius:8px;border:0;background:#2f5bd3;color:#fff;font:inherit;cursor:pointer}" +
    ".skip{padding:8px 10px;border:0;background:none;color:inherit;opacity:.7;font:inherit;cursor:pointer}" +
    ".thanks{margin:0;font-weight:600}";

  function el(tag, cls, text) {
    var node = document.createElement(tag);
    if (cls) node.className = cls;
    if (text != null) node.textContent = text;
    return node;
  }

  /** Follow the app's own theme when it declares one (`class="dark"` or
   *  `data-theme` on <html>), else the system setting the CSS reads. */
  function appTheme() {
    var root = document.documentElement;
    var theme = root.getAttribute("data-theme");
    if (theme === "dark" || root.classList.contains("dark")) return " dark";
    if (theme === "light" || root.classList.contains("light")) return " light";
    return "";
  }

  function visible(question, answers) {
    var rule = question.showIf;
    if (!rule) return true;
    var value = answers[rule.question];
    if (typeof value !== "number") return false;
    if (typeof rule.atMost === "number" && value > rule.atMost) return false;
    if (typeof rule.atLeast === "number" && value < rule.atLeast) return false;
    return true;
  }

  function choices(question) {
    switch (question.type) {
      case "nps":
        return { values: [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10], low: "Not likely", high: "Very likely" };
      case "stars":
        return { values: [1, 2, 3, 4, 5], labels: ["★", "★★", "★★★", "★★★★", "★★★★★"] };
      case "thumbs":
        return { values: [1, 0], labels: ["👍", "👎"] };
      case "choice":
        return { values: question.options || [], labels: question.options || [] };
      default:
        return null;
    }
  }

  function show(survey) {
    if (open || !survey) return;
    var host = el("div");
    host.setAttribute("data-oxy-survey", survey.id);
    host.className = "oxy-ignore";
    var root = host.attachShadow({ mode: "closed" });
    var style = el("style");
    style.textContent = CSS;
    var card = el("div", "card" + appTheme());
    card.setAttribute("role", "dialog");
    card.setAttribute("aria-label", survey.title || "Feedback");
    root.appendChild(style);
    root.appendChild(card);
    document.body.appendChild(host);
    open = host;
    var answers = {};
    var step = 0;
    /** The answers are sent: closing the thank-you card sends nothing more. */
    var finished = false;
    /** The thank-you card's own close, cleared if the person closes it first. */
    var thanksTimer = null;

    function close(dismissed) {
      clearTimeout(thanksTimer);
      if (dismissed && !finished) send(survey, answers, true);
      markSeen(survey.id);
      if (host.parentNode) host.parentNode.removeChild(host);
      // Only this card's own slot: another survey may be showing by now.
      if (open === host) open = null;
    }

    function next() {
      var questions = survey.questions || [];
      while (step < questions.length && !visible(questions[step], answers)) step += 1;
      if (step >= questions.length) {
        finished = true;
        send(survey, answers, false);
        render(null);
        thanksTimer = setTimeout(function () {
          close(false);
        }, 1800);
        return;
      }
      render(questions[step]);
    }

    function answer(question, value) {
      answers[question.id] = value;
      step += 1;
      next();
    }

    function render(question) {
      card.textContent = "";
      var x = el("button", "close", "×");
      x.setAttribute("aria-label", "Not now");
      x.onclick = function () {
        close(true);
      };
      card.appendChild(x);
      if (!question) {
        card.appendChild(el("p", "thanks", survey.thanks || "Thank you!"));
        return;
      }
      card.appendChild(el("p", "prompt", question.prompt));
      var c = choices(question);
      if (c) {
        var row = el("div", "row");
        c.values.forEach(function (value, i) {
          var b = el("button", "pick", c.labels ? c.labels[i] : String(value));
          b.setAttribute("aria-label", String(c.labels ? c.labels[i] : value));
          b.onclick = function () {
            answer(question, value);
          };
          row.appendChild(b);
        });
        card.appendChild(row);
        if (c.low) {
          var scale = el("div", "scale");
          scale.appendChild(el("span", null, c.low));
          scale.appendChild(el("span", null, c.high));
          card.appendChild(scale);
        }
        return;
      }
      var text = el("textarea");
      text.maxLength = 1000;
      text.setAttribute("aria-label", question.prompt);
      card.appendChild(text);
      var actions = el("div", "actions");
      var skip = el("button", "skip", "Skip");
      skip.onclick = function () {
        step += 1;
        next();
      };
      var go = el("button", "send", "Send");
      go.onclick = function () {
        var value = text.value.trim();
        if (value) answers[question.id] = value.slice(0, 1000);
        step += 1;
        next();
      };
      actions.appendChild(skip);
      actions.appendChild(go);
      card.appendChild(actions);
      text.focus();
    }

    next();
  }

  // ── triggers ──────────────────────────────────────────────────────────────

  var timers = [];
  /** The screen the timers were set for. */
  var scheduledFor = null;

  /** Set each matching survey's timer for the screen the page is on now. */
  function schedule() {
    timers.forEach(clearTimeout);
    timers = [];
    var path = currentPath();
    scheduledFor = path;
    surveys.forEach(function (s) {
      var t = s.trigger || {};
      if (!t.screen || path.indexOf(t.screen) !== 0) return;
      if (s.once !== false && seen(s.id)) return;
      if (typeof s.sample === "number" && Math.random() >= s.sample) return;
      timers.push(
        setTimeout(function () {
          if (currentPath().indexOf(t.screen) === 0) show(s);
        }, Math.max(0, (t.delaySeconds || 0) * 1000))
      );
    });
  }

  window.oxySurvey = {
    show: function (id) {
      var s = byId(id);
      if (s && !(s.once !== false && seen(s.id))) show(s);
    },
    open: function (id) {
      show(byId(id));
    }
  };

  /** A URL change starts the timers again only when it changed the screen. */
  function navigated() {
    if (currentPath() !== scheduledFor) schedule();
  }

  ["pushState", "replaceState"].forEach(function (name) {
    var original = history[name];
    if (typeof original !== "function") return;
    history[name] = function () {
      var result = original.apply(this, arguments);
      try {
        navigated();
      } catch (e) {
        /* never break navigation */
      }
      return result;
    };
  });
  window.addEventListener("popstate", navigated);
  schedule();
})();
