// The decision isolate's bootstrap. Runs once per isolate, BEFORE the decision
// module evaluates, and its completion value is `bind(namespace, hasReadCtx)`,
// which `session.rs` holds on to (it is never a global, so the module cannot
// replace it). `bind` returns the one dispatcher every call goes through.
//
// What it installs, and why it has to come first:
//   - Randomness (seed.rs). In a batched call (policy, businessLogic) a row
//     draws through `batch.random(row)`: its own mulberry32 stream, restarted
//     every call from (run seed, export, t, the row's entity, its scenario),
//     so a row draws the same numbers whatever its candidate and however the
//     run split its batches (review M3). Bare Math.random throws there: one
//     call computes every row, so a shared stream would hand each row
//     whatever its batch position left it. In a loader, Math.random is a
//     mulberry32 restarted every call from (run seed, export, arguments); at
//     the module's top level, from (run seed, a top-level key), which
//     session.rs writes in (the placeholder below) before the module loads.
//   - The clock: Date.now(), new Date() / Date() with no arguments,
//     performance.now() and Intl formatting of "now" all throw. A date from a
//     number still works.
//   - No memory outside the buffer budget (buffer_budget.rs): WebAssembly
//     and SharedArrayBuffer are deleted, and ArrayBuffer refuses
//     `maxByteLength`, since wasm memories, shared and resizable buffers
//     reserve their backing stores outside the budgeted allocator.
//   - No deno_core: `Deno` and `__bootstrap` are deleted once the six
//     decision ops are captured, so the module reaches no other op (the
//     timers' clock, op_timer_now, included).
//   - No ctx: a batched call (policy, businessLogic) gets the batch and nothing
//     else; `globalThis.ctx` is never defined. A JSON call (initialState,
//     currentParameters, sampler) gets the read-only ctx as its first argument
//     when the run has one: reads through the host, every write refused with
//     "decision models read only", and nothing at all outside a loader call.
//
// Transport (transport.rs): the batch header names each column's
// [offset, len] in f64 elements over one buffer; each column is a
// Float64Array `subarray` view of it. The answer is packed the same way.
//
// World mode (world.js, spliced in below by session.rs): a
// batch whose header carries `world` calls the export with frames, a frozen
// cx and strings, and packs the frame it answers with typed columns. Every
// rule above holds there too, and it has no batch.random.
(() => {
  "use strict";

  const CLOCK = "the clock is not available in a decision model";
  const clockError = () => new Error(CLOCK);
  const lock = (target, key, value) =>
    Object.defineProperty(target, key, {
      value,
      writable: false,
      configurable: false,
      enumerable: false,
    });

  const {
    op_decision_header,
    op_decision_columns,
    op_decision_row_seeds,
    op_decision_return,
    op_decision_ctx_read,
    op_decision_ctx_log,
  } = Deno.core.ops;

  // ── randomness ────────────────────────────────────────────────────────────
  // mulberry32: `advance` steps a state, `draw` turns the stepped state into
  // a uniform in [0, 1). Math.imul is captured so a module cannot bend it.
  const imul = Math.imul;
  const advance = (state) => (state + 0x6d2b79f5) | 0;
  const draw = (state) => {
    let t = imul(state ^ (state >>> 15), state | 1);
    t ^= t + imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };

  // The module's top level draws from the run's seed (session.rs fills it in).
  let rngState = __OXY_TOP_LEVEL_SEED__ | 0;
  // The batched export running, while one is (set by every dispatch).
  let batchedExport = null;
  // Whether that export is a world module's (world.js).
  let worldCall = false;
  // Bumped by every dispatch: a `batch.random` draws only in the call it was
  // handed to (review M3), never in a later one.
  let generation = 0;
  lock(Math, "random", function random() {
    if (batchedExport !== null && worldCall) {
      throw new Error(
        `Math.random is not available in \`${batchedExport}\`: a world module is pure, so it draws nothing.`,
      );
    }
    if (batchedExport !== null) {
      throw new Error(
        `Math.random is not available in \`${batchedExport}\`: a batched export computes ` +
          "every row in one call, so its draws would depend on how the run batched its rows. " +
          "Draw with batch.random(row), one stream per entity and scenario.",
      );
    }
    rngState = advance(rngState);
    return draw(rngState);
  });

  // `batch.random(row)` over a batch of `rows` rows. Each row's state starts
  // from its (scenario, entity) seed — row r's is seeds[r % (S × E)], since
  // rows run candidate × scenario × entity — fetched on the first draw.
  const describeRow = (row) => (typeof row === "string" ? JSON.stringify(row) : String(row));
  const rowRandom = (rows, exportName) => {
    const born = generation;
    let states = null;
    const start = () => {
      const bytes = op_decision_row_seeds();
      const seeds = new Uint32Array(bytes.slice().buffer);
      const fresh = new Int32Array(rows);
      for (let r = 0; r < rows; r++) fresh[r] = seeds[r % seeds.length];
      return fresh;
    };
    return function random(row) {
      // A kept one would continue its call's streams (draws then depend on
      // call history) or, never having drawn, take this call's row seeds.
      if (born !== generation) {
        throw new Error(
          `this batch.random was kept past the call of \`${exportName}\` it was handed to; ` +
            "draw with the batch.random of the batch the current call receives.",
        );
      }
      if (!Number.isInteger(row) || row < 0 || row >= rows) {
        throw new RangeError(
          `batch.random(row) takes a row of this batch, an integer from 0 to ${rows - 1}; ` +
            `got ${describeRow(row)}`,
        );
      }
      states ??= start();
      const state = advance(states[row]);
      states[row] = state;
      return draw(state);
    };
  };

  // ── the clock ─────────────────────────────────────────────────────────────
  const RealDate = globalThis.Date;
  function PureDate(...args) {
    if (new.target === undefined || args.length === 0) throw clockError();
    return Reflect.construct(RealDate, args, new.target);
  }
  lock(PureDate, "name", "Date");
  PureDate.prototype = RealDate.prototype;
  PureDate.UTC = RealDate.UTC;
  PureDate.parse = RealDate.parse;
  PureDate.now = () => {
    throw clockError();
  };
  lock(RealDate.prototype, "constructor", PureDate);
  lock(globalThis, "Date", PureDate);
  lock(
    globalThis,
    "performance",
    Object.freeze({
      now() {
        throw clockError();
      },
    }),
  );
  delete globalThis.Temporal;
  if (typeof Intl !== "undefined" && Intl.DateTimeFormat) {
    const proto = Intl.DateTimeFormat.prototype;
    const format = Object.getOwnPropertyDescriptor(proto, "format");
    if (format && format.get) {
      Object.defineProperty(proto, "format", {
        configurable: false,
        get() {
          const bound = format.get.call(this);
          return (date) => {
            if (date === undefined) throw clockError();
            return bound(date);
          };
        },
      });
    }
    const formatToParts = proto.formatToParts;
    lock(proto, "formatToParts", function (date) {
      if (date === undefined) throw clockError();
      return formatToParts.call(this, date);
    });
  }

  // ── no memory outside the buffer budget ───────────────────────────────────
  delete globalThis.WebAssembly;
  delete globalThis.SharedArrayBuffer;
  const RealArrayBuffer = globalThis.ArrayBuffer;
  // Never forwards `options`, so no buffer made here is resizable whatever the
  // options object does; one that asks to be is refused loudly. Typed-array
  // constructors use the intrinsic and are unaffected; `instanceof` holds
  // because the prototype is shared.
  function PureArrayBuffer(length, options) {
    if (new.target === undefined) {
      throw new TypeError("Constructor ArrayBuffer requires 'new'");
    }
    if (options !== null && typeof options === "object" && options.maxByteLength !== undefined) {
      throw new RangeError("a resizable ArrayBuffer is not available in a decision model");
    }
    return Reflect.construct(RealArrayBuffer, [length], new.target);
  }
  lock(PureArrayBuffer, "name", "ArrayBuffer");
  lock(PureArrayBuffer, "prototype", RealArrayBuffer.prototype);
  lock(PureArrayBuffer, "isView", RealArrayBuffer.isView);
  lock(RealArrayBuffer.prototype, "constructor", PureArrayBuffer);
  lock(globalThis, "ArrayBuffer", PureArrayBuffer);

  // ── no deno_core ──────────────────────────────────────────────────────────
  // deno_core's own JS captured what it needs at init; nothing reads these
  // globals afterwards (Deno's runtime deletes them the same way).
  delete globalThis.Deno;
  delete globalThis.__bootstrap;

  // ── errors ────────────────────────────────────────────────────────────────
  // Not reachable from the module: only this file throws one.
  class ShapeError extends Error {}

  const describe = (v) =>
    v === null ? "null" : Array.isArray(v) ? "an array" : typeof v;

  // `message` plus the first stack frame, so a plain throw still says where.
  const describeThrow = (e) => {
    try {
      if (e instanceof Error || (e && typeof e === "object" && "message" in e)) {
        const message = String(e.message);
        const frame = String(e.stack || "")
          .split("\n")
          .map((line) => line.trim())
          .find((line) => line.startsWith("at "));
        return frame ? `${message} (${frame})` : message;
      }
      return String(e);
    } catch {
      return "a value that is not an Error";
    }
  };

  // `rows` bounds the row a DecisionRowError may name (a batched call); a JSON
  // call passes Infinity. A row outside it, or not an integer, names no row.
  const failure = (e, rows) => {
    if (e instanceof ShapeError) return { kind: "shape", why: e.message };
    if (e && e.name === "DecisionRowError") {
      const row = e.row;
      const inBatch = Number.isInteger(row) && row >= 0 && row < rows;
      return { kind: "thrown", row: inBatch ? row : null, why: String(e.message) };
    }
    return { kind: "thrown", row: null, why: describeThrow(e) };
  };

  // ── the batch in ──────────────────────────────────────────────────────────
  const readBatch = (exportName) => {
    const header = JSON.parse(op_decision_header());
    const bytes = op_decision_columns();
    const all =
      bytes.byteOffset % 8 === 0
        ? new Float64Array(bytes.buffer, bytes.byteOffset, bytes.byteLength / 8)
        : new Float64Array(bytes.slice().buffer);
    const batch = { t: header.t, shape: header.shape, random: rowRandom(header.shape.rows, exportName) };
    for (const group of Object.keys(header.columns)) {
      const fields = {};
      const spans = header.columns[group];
      for (const field of Object.keys(spans)) {
        const [offset, len] = spans[field];
        fields[field] = all.subarray(offset, offset + len);
      }
      batch[group] = fields;
    }
    return batch;
  };

  // ── the answer out ────────────────────────────────────────────────────────
  const isNumberView = (v) =>
    ArrayBuffer.isView(v) &&
    !(v instanceof DataView) &&
    !(v instanceof BigInt64Array) &&
    !(v instanceof BigUint64Array);

  const isPlainObject = (v) =>
    v !== null && typeof v === "object" && !Array.isArray(v) && !ArrayBuffer.isView(v);

  // Every `[group, field, values]` the answer holds, each checked a column.
  const answerColumns = (result) => {
    if (result === null || typeof result !== "object" || Array.isArray(result)) {
      throw new ShapeError(
        `the export returned ${describe(result)}, not an object of column groups`,
      );
    }
    return Object.keys(result).flatMap((group) => groupColumns(group, result[group]));
  };

  // One group's `[group, field, values]`, each an array of numbers.
  const groupColumns = (group, fields) => {
    if (!isPlainObject(fields)) {
      throw new ShapeError(`${group} is ${describe(fields)}, not an object of columns`);
    }
    return Object.keys(fields).map((field) => {
      const values = fields[field];
      if (!isNumberView(values) && !Array.isArray(values)) {
        throw new ShapeError(`${group}.${field} is ${describe(values)}, not an array of numbers`);
      }
      return [group, field, values];
    });
  };

  // `values` into `out` at `offset`; a plain array's every entry must be a number.
  const copyColumn = (out, offset, [group, field, values]) => {
    if (!Array.isArray(values)) {
      out.set(values, offset);
      return;
    }
    for (let i = 0; i < values.length; i++) {
      const v = values[i];
      if (typeof v !== "number") {
        throw new ShapeError(`${group}.${field}[${i}] is ${describe(v)}, not a number`);
      }
      out[offset + i] = v;
    }
  };

  const answerBatch = (result) => {
    const columns = answerColumns(result);
    const total = columns.reduce((n, [, , values]) => n + values.length, 0);
    const out = new Float64Array(total);
    const header = { columns: Object.create(null) };
    let offset = 0;
    for (const column of columns) {
      const [group, field, values] = column;
      copyColumn(out, offset, column);
      (header.columns[group] ??= Object.create(null))[field] = [offset, values.length];
      offset += values.length;
    }
    try {
      op_decision_return(JSON.stringify(header), new Uint8Array(out.buffer));
    } catch (e) {
      throw new ShapeError(String(e && e.message));
    }
    return { kind: "ok" };
  };

  // A typed array answers as a plain array (JSON.stringify would make it an
  // object keyed "0", "1", …), so a sampler can return its Float64Array.
  const plainArrays = (_key, v) => (isNumberView(v) ? Array.from(v) : v);

  const answerJson = (result) => {
    let json;
    try {
      json = JSON.stringify(result, plainArrays);
    } catch (e) {
      throw new ShapeError(`the answer is not JSON: ${describeThrow(e)}`);
    }
    return { kind: "ok", json: json === undefined ? "null" : json };
  };

  // A sync answer is finished now; an async one when it settles.
  const settle = (value, finish, fail) => {
    if (value !== null && typeof value === "object" && typeof value.then === "function") {
      return Promise.resolve(value).then((v) => {
        try {
          return finish(v);
        } catch (e) {
          return fail(e);
        }
      }, fail);
    }
    return finish(value);
  };

  // ── the read-only ctx ─────────────────────────────────────────────────────
  // What a loader (initialState, currentParameters, sampler) reads through:
  // the same host ops a function's ctx reaches, run as the app, reads only.
  // Every write a function's ctx has is here too, and refuses. The ops
  // themselves refuse outside a loader call, so a ctx a loader stashed in
  // module state is inert in policy and businessLogic.
  const READ_ONLY = "decision models read only";
  const refuse = async () => {
    throw new Error(READ_ONLY);
  };
  const read = async (what, payload) => {
    const parsed = JSON.parse(await op_decision_ctx_read(what, JSON.stringify(payload ?? null)));
    if (parsed && parsed.__oxyError) {
      const err = new Error(parsed.message);
      err.name = parsed.__oxyError;
      throw err;
    }
    return parsed;
  };
  const deepFreeze = (o) => {
    for (const v of Object.values(o)) {
      if (v && typeof v === "object") deepFreeze(v);
    }
    return Object.freeze(o);
  };
  const readCtx = deepFreeze({
    query: (sql) => read("query", { sql: String(sql) }),
    semantic: { query: (spec) => read("semantic.query", spec) },
    oltp: {
      query: async (sql, params) =>
        (await read("oltp.query", { sql: String(sql), params: params ?? [] })).rows,
      exec: refuse,
      tx: refuse,
    },
    airhouse: {
      query: (sql) => read("airhouse.query", { sql: String(sql) }),
      exec: refuse,
      append: refuse,
    },
    log: (...args) => op_decision_ctx_log("info", args.map(String).join(" ")),
    warehouse: { insert: refuse, exec: refuse, upsert: refuse },
    tx: refuse,
    fetch: refuse,
    secrets: { set: refuse },
    email: { send: refuse },
    notify: refuse,
    storage: {
      getUploadUrl: refuse,
      put: refuse,
      delete: refuse,
      copy: refuse,
    },
  });

  // ── world mode ────────────────────────────────────────────────────────────
  const world = __OXY_WORLD_MODE__({
    ShapeError,
    deepFreeze,
    describe,
    isPlainObject,
    op_decision_return,
  });

  return function bind(ns, hasReadCtx) {
    const exportOf = (name) => {
      const fn = ns[name];
      if (typeof fn !== "function") {
        throw new ShapeError(`the module exports no function named \`${name}\``);
      }
      return fn;
    };
    return function dispatch(name, seed, mode, argsJson) {
      generation += 1;
      rngState = seed | 0;
      batchedExport = mode === "json" ? null : name;
      worldCall = mode === "world";
      let rows = mode === "json" ? Infinity : 0;
      const fail = (e) => failure(e, rows);
      const callJson = (fn) => {
        const args = JSON.parse(argsJson);
        const ctx = hasReadCtx ? readCtx : undefined;
        return settle(fn(ctx, ...args), answerJson, fail);
      };
      const callBatch = (fn) => {
        const batch = readBatch(name);
        rows = batch.shape.rows;
        // Exactly one argument: the batch. Never a ctx.
        return settle(fn(batch), answerBatch, fail);
      };
      const callWorld = () => {
        const fn = world.exportOf(ns, name);
        const header = JSON.parse(op_decision_header());
        rows = header.shape.rows;
        return settle(world.call(fn, header, op_decision_columns()), world.answer, fail);
      };
      try {
        if (worldCall) return callWorld();
        const fn = exportOf(name);
        return mode === "json" ? callJson(fn) : callBatch(fn);
      } catch (e) {
        return fail(e);
      }
    };
  };
})();
