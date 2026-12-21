// Part of the session recorder (`recorder.js`; assembled by `replay::script`):
// the app's requests (`oxy-network`): method, path without its query, status
// and duration. Never a header or a body. The recorder's own posts
// (`/__oxy/...`) are neither reported nor counted.
//
// A request the app aborts within `CANCEL_MS` of starting it (a superseded
// query, an upload the person moved on from) is `cancelled: true`, not a
// failure. One aborted later stays a failure: the SDK gives up on a request
// after 30 s, and that is a request that did not answer.
function oxyReplayNetwork(ctx) {
  var CANCEL_MS = 10000;
  /** Requests the app started: a click that starts one was answered. */
  var started = 0;

  /** A request URL as the recorder keeps it: path only for this origin, host
   *  and path for another, never the query string. */
  function requestPath(url) {
    try {
      var u = new URL(url, location.href);
      var path = ctx.privacy.cut(u.pathname, 200);
      return u.origin === location.origin ? path : u.host + path;
    } catch (e) {
      return "";
    }
  }

  /** The URL `fetch` was given: a string, a `URL`, or a `Request`. */
  function pathOf(input) {
    if (typeof input === "string") return requestPath(input);
    if (typeof URL !== "undefined" && input instanceof URL) return requestPath(input.href);
    return requestPath(input && input.url ? input.url : String(input || ""));
  }

  function isOwn(path) {
    return path.indexOf("/__oxy/") !== -1;
  }

  function report(req, status, cancelled) {
    var payload = { method: req.method, path: req.path, status: status, ms: Date.now() - req.started };
    if (cancelled && payload.ms < CANCEL_MS) payload.cancelled = true;
    ctx.custom("oxy-network", payload);
  }

  function reportResponse(req, res) {
    report(req, res.status, false);
  }

  function reportFailure(req, err) {
    report(req, 0, !!err && err.name === "AbortError");
  }

  function watchFetch() {
    var originalFetch = window.fetch;
    window.fetch = function (input, init) {
      var req = {
        method: String((init && init.method) || (input && input.method) || "GET").toUpperCase(),
        path: pathOf(input),
        started: Date.now()
      };
      var result = originalFetch.apply(this, arguments);
      if (!req.path || isOwn(req.path)) return result;
      started += 1;
      result.then(
        function (res) {
          reportResponse(req, res);
        },
        function (err) {
          reportFailure(req, err);
        }
      );
      return result;
    };
  }

  function watchXhr(proto) {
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
        started += 1;
        req.started = Date.now();
        req.aborted = false;
        this.addEventListener("abort", function () {
          req.aborted = true;
        });
        this.addEventListener("loadend", function () {
          report(req, this.status, req.aborted);
        });
      }
      return send.apply(this, arguments);
    };
  }

  function watch() {
    if (typeof window.fetch === "function") watchFetch();
    if (window.XMLHttpRequest) watchXhr(XMLHttpRequest.prototype);
  }

  return {
    watch: watch,
    started: function () {
      return started;
    }
  };
}
