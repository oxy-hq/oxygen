// Part of the session recorder (`recorder.js`; assembled by `replay::script`):
// sending. Events are buffered, cut into numbered chunks, gzipped where the
// browser can, and posted to `<base>__oxy/replay`, one compression at a time
// so chunks keep their order. Every chunk says `r: 2` (this recorder's
// revision); a server that does not know it ignores it.
//
// A send that fails (no network, a 5xx, a 429, no answer within 15 s) is not
// dropped: the chunk is resent with the same body and the same `seq` after 2 s
// and again after 8 s (the server keeps one row per seq, so a chunk that did
// land the first time is not stored twice), while the chunks after it keep
// going. At most three wait at once; a fourth failure, or a third failed
// attempt, loses the oldest. Nothing is sent while the browser says it is
// offline. After a loss, the first send that works is followed by a fresh full
// snapshot (`oxy-meta` `recovered: 1`) so the replay after the gap is right
// again: at most three per recording, ten minutes apart.
function oxyReplayTransport(ctx) {
  var ENDPOINT = ctx.base + "__oxy/replay";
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
  var TIMEOUT_MS = 15000;
  /** Waits before each resend of a failed chunk. */
  var RETRY_MS = [2000, 8000];
  var MAX_RETRIES = 3;
  /** Chunks held while offline (two minutes); older ones are lost. */
  var MAX_QUEUE = 24;
  var MAX_RECOVERIES = 3;
  var RECOVERY_GAP_MS = 10 * 60 * 1000;

  var seq = 0;
  var buffer = [];
  /** Event lists waiting to be sent, in order, one chunk each. */
  var queue = [];
  /** The chunk being compressed, `{ json, size, seq, sent, tries }`, or null.
   *  Its `seq` is reserved when compression starts, so a page that hides or
   *  goes away meanwhile can still send it (uncompressed, keepalive) and
   *  number what follows it. The next chunk waits for it. */
  var inflight = null;
  /** Chunks a send failed for, oldest first, each waiting on `timer`. */
  var retries = [];
  var stopped = false;
  var stopRecorder = null;
  /** The page is hidden: the interval sends nothing (a full buffer still does). */
  var paused = false;
  /** A chunk was lost since the last recovery snapshot. */
  var lost = false;
  var recoveries = 0;
  var lastRecovery = 0;

  /** Bytes of keepalive requests still in flight. The browser refuses a
   *  keepalive request once the page's in-flight ones pass 64 KiB together,
   *  and a closing tab sends from both `visibilitychange` and `pagehide`, so
   *  each starts from what the other left. */
  var keepaliveBytes = 0;

  function online() {
    return navigator.onLine !== false;
  }

  /** POST `payload`; the outcome goes to `answered` or `failed` for `chunk`. */
  function post(payload, gzipped, unloading, chunk) {
    var headers = { "content-type": "application/json" };
    if (gzipped) headers["content-encoding"] = "gzip";
    var held = unloading ? bytesOf(payload) : 0;
    var abort = typeof AbortController === "function" ? new AbortController() : null;
    var timer = abort ? setTimeout(function () { abort.abort(); }, TIMEOUT_MS) : null;
    keepaliveBytes += held;
    var done = function () {
      keepaliveBytes -= held;
      clearTimeout(timer);
    };
    var init = { method: "POST", headers: headers, body: payload, credentials: "same-origin", keepalive: !!unloading };
    if (abort) init.signal = abort.signal;
    try {
      fetch(ENDPOINT, init).then(
        function (res) {
          done();
          answered(res.status, chunk);
        },
        function () {
          done();
          failed(chunk);
        }
      );
    } catch (e) {
      done();
      failed(chunk);
    }
  }

  /** The server's answer for `chunk`. 413 or 400 means this page produces
   *  chunks the server will never take: recording on would only spend the
   *  device's battery. Another 4xx is a refusal a resend would not change: the
   *  chunk is given up, and when it was a resend that is a loss, so a recovery
   *  snapshot can follow once a send works. */
  function answered(status, chunk) {
    if (chunk) chunk.unloading = false;
    if (status >= 200 && status < 300) delivered(chunk);
    else if (status === 413 || status === 400) stop();
    else if (status === 429 || status >= 500) failed(chunk);
    else if (retries.indexOf(chunk) !== -1) lose(chunk);
  }

  function delivered(chunk) {
    forget(chunk);
    if (lost && mayRecover()) recover();
  }

  function forget(chunk) {
    var at = retries.indexOf(chunk);
    if (at === -1) return;
    clearTimeout(chunk.timer);
    retries.splice(at, 1);
  }

  /** A send of `chunk` failed: wait and resend it, or lose it. */
  function failed(chunk) {
    if (stopped || !chunk) return;
    chunk.unloading = false;
    chunk.tries += 1;
    if (chunk.tries > RETRY_MS.length) return lose(chunk);
    if (retries.indexOf(chunk) === -1) {
      if (retries.length >= MAX_RETRIES) lose(retries[0]);
      retries.push(chunk);
    }
    clearTimeout(chunk.timer);
    chunk.timer = setTimeout(function () {
      resend(chunk);
    }, RETRY_MS[chunk.tries - 1]);
  }

  function lose(chunk) {
    forget(chunk);
    lost = true;
  }

  /** Send a failed chunk again: the same body, the same `seq`. While offline
   *  it waits for the `online` event instead. */
  function resend(chunk) {
    chunk.timer = null;
    if (stopped || retries.indexOf(chunk) === -1 || !online()) return;
    compress(chunk.json, chunk.size).then(function (out) {
      if (out.size <= MAX_SENT_BYTES) post(out.body, out.gzipped, false, chunk);
      else lose(chunk);
    });
  }

  function mayRecover() {
    if (recoveries >= MAX_RECOVERIES) return false;
    return recoveries === 0 || Date.now() - lastRecovery >= RECOVERY_GAP_MS;
  }

  /** A full snapshot, so what follows a lost chunk plays on the right page. */
  function recover() {
    lost = false;
    recoveries += 1;
    lastRecovery = Date.now();
    try {
      ctx.record.takeFullSnapshot(true);
    } catch (e) {
      /* not recording */
    }
    ctx.custom("oxy-meta", { rev: 2, recovered: 1 });
  }

  function bytesOf(text) {
    return new Blob([text]).size;
  }

  function chunkJson(events, n) {
    return JSON.stringify({ v: 1, rid: ctx.rid, seq: n, b: ctx.app.buildId || "", r: 2, events: events });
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
   *  until it fits what the server takes. Held while offline. */
  function pump() {
    if (inflight || stopped || !queue.length || !online()) return;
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
    var chunk = { json: json, size: size, seq: seq, sent: false, tries: 0, timer: null };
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
      post(out.body, out.gzipped, false, chunk);
    } else if (!chunk.sent) {
      if (seq === chunk.seq + 1) seq = chunk.seq;
      splitBack(events);
    }
    pump();
  }

  /** Queue what was recorded since the last flush, and send it. A queue that
   *  outgrows `MAX_QUEUE` (offline) loses its oldest chunk. */
  function flush() {
    if (!buffer.length || stopped) return;
    queue.push(buffer);
    buffer = [];
    if (queue.length > MAX_QUEUE) {
      queue.shift();
      lost = true;
    }
    pump();
  }

  /** Send the failed chunks waiting to be resent, oldest first, under their
   *  own `seq`, as far as they fit `room`: the room left. Each keeps its seq,
   *  and the server orders by seq, so what follows one that does not fit (it
   *  stays on its resend timer) need not wait for it. One already on its way
   *  by keepalive (`unloading`, a closing tab's `visibilitychange` before its
   *  `pagehide`) is not sent twice. */
  function sendRetries(room) {
    for (var i = 0; i < retries.length; i += 1) {
      var chunk = retries[i];
      if (chunk.unloading || chunk.size > room) continue;
      clearTimeout(chunk.timer);
      chunk.timer = null;
      chunk.unloading = true;
      post(chunk.json, false, true, chunk);
      room -= chunk.size;
    }
    return room;
  }

  /** Send the chunk in flight by keepalive when it fits `room`: the room
   *  left, or -1 when it does not fit (what follows it waits for it). */
  function sendInflight(room) {
    if (room < 0 || !inflight || inflight.sent) return room;
    if (inflight.size > room) return -1;
    post(inflight.json, false, true, inflight);
    inflight.sent = true;
    return room - inflight.size;
  }

  /** The page is hidden or going away, and a closing tab fires both before it
   *  is gone: no time to compress or to wait. The chunks waiting to be resent,
   *  the chunk in flight and what is queued go now as keepalive requests, in
   *  order, while they fit the 60 KiB all of the page's keepalive requests
   *  share (`keepaliveBytes`); the rest stays queued for the normal path, which
   *  still runs for a tab that was only switched away from (or comes back
   *  from the back-forward cache). */
  function flushUnloading() {
    if (stopped || !online()) return;
    if (buffer.length) {
      queue.push(buffer);
      buffer = [];
    }
    var room = sendInflight(sendRetries(MAX_UNLOAD_BYTES - keepaliveBytes));
    if (room < 0) return;
    while (queue.length && seq <= MAX_SEQ) {
      var json = chunkJson(queue[0], seq);
      var size = bytesOf(json);
      if (size > room) return;
      queue.shift();
      post(json, false, true, { json: json, size: size, seq: seq, sent: true, tries: 0, timer: null });
      seq += 1;
      room -= size;
    }
  }

  function isVisibility(event) {
    return event && event.type === 5 && event.data && event.data.tag === "oxy-visibility";
  }

  /** The page is hidden or going away: `record` adds what it says at this
   *  moment (`hidden`, `gone`, the field it left), and everything goes by
   *  keepalive as `flushUnloading` sends it, in one chunk when it fits. When
   *  some of what the page held before does not fit the room (a screen change
   *  in its last seconds can be larger), that used to hold back this moment's
   *  events with it, and Live kept a person who had left listed as idle for 15
   *  minutes. They then go alone, under the next `seq`, together with every
   *  visibility state still queued before them; what stays queued goes the
   *  normal way (or not at all, from a page that is gone) under a later `seq`,
   *  with no state of its own to contradict theirs, since Live reads the last
   *  state in `seq` order. A replay orders events by time. */
  function lastWords(record) {
    var start = buffer.length;
    record();
    // A full buffer sent meanwhile leaves only what came after it.
    var words = buffer.length >= start ? buffer.length - start : buffer.length;
    flushUnloading();
    var last = queue[queue.length - 1];
    if (!words || !last || last.length < words || stopped || !online() || seq > MAX_SEQ) return;
    var states = [];
    var rest = queue.map(function (events, i) {
      var held = i === queue.length - 1 ? events.slice(0, events.length - words) : events;
      return held.filter(function (event) {
        if (!isVisibility(event)) return true;
        states.push(event);
        return false;
      });
    });
    var json = chunkJson(states.concat(last.slice(last.length - words)), seq);
    var size = bytesOf(json);
    if (size > MAX_UNLOAD_BYTES - keepaliveBytes) return;
    queue = rest.filter(function (events) {
      return events.length > 0;
    });
    post(json, false, true, { json: json, size: size, seq: seq, sent: true, tries: 0, timer: null });
    seq += 1;
  }

  function stop() {
    if (stopped) return;
    stopped = true;
    try {
      if (stopRecorder) stopRecorder();
    } catch (e) {
      /* already stopped */
    }
    retries.forEach(function (chunk) {
      clearTimeout(chunk.timer);
    });
    retries = [];
    buffer = [];
    queue = [];
  }

  /** One event from rrweb, held for the next chunk. */
  function push(event) {
    buffer.push(event);
    if (buffer.length >= MAX_BUFFER) flush();
  }

  /** Back online: resend what waited, then the queue. */
  function reconnected() {
    retries.slice().forEach(function (chunk) {
      if (!chunk.timer && !chunk.unloading) resend(chunk);
    });
    pump();
  }

  function start() {
    setInterval(function () {
      if (!paused) flush();
    }, FLUSH_MS);
    window.addEventListener("online", reconnected);
  }

  return {
    start: start,
    push: push,
    pump: pump,
    flushUnloading: flushUnloading,
    lastWords: lastWords,
    stop: stop,
    isStopped: function () {
      return stopped;
    },
    /** rrweb's own stop, called when the recording stops. */
    onStop: function (fn) {
      stopRecorder = fn;
    },
    /** While the page is hidden, the interval sends nothing. */
    pause: function (hidden) {
      paused = hidden;
    }
  };
}
