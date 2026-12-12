/*
 * Oxy custom-app boot kick — injected into every served HTML document, in the
 * same inline <script> as `runtime.js` but BEFORE it, so it runs ahead of the
 * app's own module script (module scripts are deferred; this one is not).
 *
 * A custom app fetches each chart's data only after its bundle has downloaded,
 * parsed and mounted. The SDK records the queries a screen asked for
 * (`localStorage["oxy-boot:<projectId>:<pathname>"]`, written on a previous
 * load); this script replays them as ONE request, `POST
 * /api/projects/<projectId>/boot`, while the bundle is still downloading, and
 * exposes the answers as `window.__OXY_BOOT__` for the SDK to pick up.
 *
 * The request is exactly the one the SDK's own fetcher sends for a same-origin
 * `/api/projects/…` call: a relative URL (so the same origin on the subpath,
 * custom-app-subdomain and org-subdomain surfaces), `credentials: "include"`,
 * and the `x-oxy-app` header from `window.__OXY_APP__.appId` (`withAppHeader`
 * in the SDK). The server's gates therefore treat it identically.
 *
 * Contract (frozen; the SDK and the server code against it):
 *   - recorded set: `{"v":1,"queries":[{"id","kind":"query"|"semantic","body"}]}`,
 *     1 to 12 entries;
 *   - response: 200 `application/x-ndjson`, one `{"id","status","body"}` line per
 *     item in completion order; anything else means no boot data;
 *   - `__OXY_BOOT__ = { v: 1, get(id), done }`. `get(id)` is a Promise of
 *     `{status, body}` for a requested id (undefined otherwise); it resolves
 *     the moment that id's line arrives, and rejects if the request fails,
 *     answers non-200, or the stream ends without that id. `done` resolves when
 *     the stream ends and never rejects.
 *
 * Never breaks the page: every failure leaves the global unset or with
 * rejecting promises, and nothing is logged. Viewer-agnostic: it reads only
 * what the page and the browser already hold, so the memoized HTML is untouched.
 */
(function () {
  "use strict";
  var MAX_QUERIES = 12;

  var app = window.__OXY_APP__;
  if (!app || typeof app !== "object") return;
  if (typeof app.projectId !== "string" || !app.projectId) return;
  if (typeof fetch !== "function" || typeof TextDecoder !== "function") return;

  function validEntry(q) {
    return (
      !!q &&
      typeof q === "object" &&
      typeof q.id === "string" &&
      (q.kind === "query" || q.kind === "semantic") &&
      "body" in q
    );
  }

  // The recorded set for this page, or null for "nothing to replay".
  function readRecorded() {
    try {
      var raw = localStorage.getItem("oxy-boot:" + app.projectId + ":" + location.pathname);
      if (!raw) return null;
      var set = JSON.parse(raw);
      if (!set || set.v !== 1 || !Array.isArray(set.queries)) return null;
      var qs = set.queries;
      if (qs.length < 1 || qs.length > MAX_QUERIES) return null;
      for (var i = 0; i < qs.length; i++) if (!validEntry(qs[i])) return null;
      return qs;
    } catch (e) {
      return null;
    }
  }

  function noop() {}

  function kick(queries) {
    var slots = new Map();
    var ended = false;
    var finish;
    var done = new Promise(function (resolve) {
      finish = resolve;
    });
    queries.forEach(function (q) {
      if (slots.has(q.id)) return;
      var slot = { settled: false };
      slot.promise = new Promise(function (resolve, reject) {
        slot.resolve = resolve;
        slot.reject = reject;
      });
      // A rejection nobody has asked for yet is not an "unhandled rejection":
      // the SDK may never call get(id), or call it later.
      slot.promise.catch(noop);
      slots.set(q.id, slot);
    });

    function settle(slot, ok, value) {
      if (slot.settled) return;
      slot.settled = true;
      if (ok) slot.resolve(value);
      else slot.reject(value);
    }
    function end(reason) {
      if (ended) return;
      ended = true;
      slots.forEach(function (slot) {
        settle(slot, false, new Error(reason));
      });
      finish();
    }
    function onLine(line) {
      if (!line) return;
      var item;
      try {
        item = JSON.parse(line);
      } catch (e) {
        return;
      }
      var slot = item && typeof item.id === "string" ? slots.get(item.id) : undefined;
      if (slot) settle(slot, true, { status: item.status, body: item.body });
    }

    window.__OXY_BOOT__ = {
      v: 1,
      get: function (id) {
        var slot = slots.get(id);
        return slot ? slot.promise : undefined;
      },
      done: done
    };

    function pump(reader) {
      var decoder = new TextDecoder();
      var buffer = "";
      function step(result) {
        if (result.done) {
          onLine((buffer + decoder.decode()).trim());
          return end("boot: stream ended without this id");
        }
        buffer += decoder.decode(result.value, { stream: true });
        var nl;
        while ((nl = buffer.indexOf("\n")) >= 0) {
          onLine(buffer.slice(0, nl).trim());
          buffer = buffer.slice(nl + 1);
        }
        return reader.read().then(step);
      }
      return reader.read().then(step);
    }

    var headers = { "content-type": "application/json" };
    // Same as the SDK's `withAppHeader`: absent appId means no header.
    if (typeof app.appId === "string" && app.appId) headers["x-oxy-app"] = app.appId;
    try {
      fetch("/api/projects/" + app.projectId + "/boot", {
        method: "POST",
        credentials: "include",
        headers: headers,
        body: JSON.stringify({ v: 1, queries: queries })
      })
        .then(function (resp) {
          if (!resp || resp.status !== 200 || !resp.body || !resp.body.getReader) {
            throw new Error("boot: no data");
          }
          return pump(resp.body.getReader());
        })
        .catch(function () {
          end("boot: request failed");
        });
    } catch (e) {
      end("boot: request failed");
    }
  }

  var queries = readRecorded();
  if (!queries) return;
  // A prerender mounts the app, which finds no `__OXY_BOOT__` and fetches for
  // itself; kicking later would repeat queries nobody reads. Skip it outright.
  if (document.prerendering) return;
  kick(queries);
})();
