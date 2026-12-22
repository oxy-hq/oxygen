// World mode (Airdynamic §9.2), the half of the dispatcher a world call takes.
// Not a script of its own: session.rs splices this expression into
// bootstrap.js at its world-mode placeholder, inside its closure, and bootstrap.js
// hands it what it needs. Every rule of the purity shim holds here too.
//
// The batch header's `world` is { cx, args }. Each arg spec becomes one
// argument, in order: {"cx": true} the frozen context, {"frame": group} a
// frame built from that column group, {"string": s} the string. A frame is
// { length, [column]: Float64Array | Int32Array | Uint8Array | string[] },
// one value per row; a dictionary column's code -1 is null. A frame's length
// is its group's (every column of a group has it); frames may differ. transport.rs and
// world_transport.rs have checked the header and the buffer before this runs.
//
// The answer is one frame of any length (up to the host's cap). Its columns go under the answer group `out`, by
// type: Float64Array → f64, Int32Array → i32, Uint8Array → u8, string[]
// (each a string or null) → a dictionary. Packed as the wire's packer packs:
// the f64 section, then each typed column, 4-byte aligned, u8 padded.
(({ ShapeError, deepFreeze, describe, isPlainObject, op_decision_return }) => {
  const OUT = "out";

  const exportOf = (ns, name) => {
    const fn = ns[name];
    if (typeof fn !== "function") {
      throw new ShapeError(`missing export \`${name}\`: the world module has no function by that name`);
    }
    return fn;
  };

  // `len` elements of `Type` at `byteOffset` into `bytes`: a view when
  // aligned, else a copy.
  const viewOf = (Type, bytes, byteOffset, len) => {
    const at = bytes.byteOffset + byteOffset;
    if (at % Type.BYTES_PER_ELEMENT === 0) return new Type(bytes.buffer, at, len);
    const end = byteOffset + len * Type.BYTES_PER_ELEMENT;
    return new Type(bytes.slice(byteOffset, end).buffer);
  };

  const typedColumn = (bytes, span) => {
    if (span.dtype === "u8") return viewOf(Uint8Array, bytes, span.byte_offset, span.len);
    const codes = viewOf(Int32Array, bytes, span.byte_offset, span.len);
    if (span.dtype === "i32") return codes;
    const dict = span.dict ?? [];
    return Object.freeze(Array.from(codes, (c) => (c === -1 ? null : dict[c])));
  };

  // The f64 section ends where the first typed column starts.
  const f64Section = (header, bytes) => {
    let end = bytes.byteLength;
    for (const fields of Object.values(header.typed ?? {})) {
      for (const span of Object.values(fields)) end = Math.min(end, span.byte_offset);
    }
    return viewOf(Float64Array, bytes, 0, end / 8);
  };

  // A group's columns all have one length (world_transport.rs checked it).
  const frameOf = (header, bytes, group) => {
    const frame = { length: 0 };
    const f64 = f64Section(header, bytes);
    for (const [field, [offset, len]] of Object.entries(header.columns[group] ?? {})) {
      frame[field] = f64.subarray(offset, offset + len);
      frame.length = len;
    }
    for (const [field, span] of Object.entries(header.typed?.[group] ?? {})) {
      frame[field] = typedColumn(bytes, span);
      frame.length = span.len;
    }
    return Object.freeze(frame);
  };

  // The export's arguments, in the header's order. No batch, no ctx, no random.
  const call = (fn, header, bytes) => {
    const { cx, args } = header.world;
    const context = deepFreeze({
      params: { ...cx.params },
      seed: cx.seed,
      stage: cx.stage,
      settledThrough: cx.settledThrough,
    });
    const argOf = (spec) => {
      if ("cx" in spec) return context;
      if ("frame" in spec) return frameOf(header, bytes, spec.frame);
      return spec.string;
    };
    return fn(...args.map(argOf));
  };

  // ── the answer ────────────────────────────────────────────────────────────
  const KINDS = [
    [Float64Array, "f64"],
    [Int32Array, "i32"],
    [Uint8Array, "u8"],
  ];

  // A string[] column's codes and dictionary; anything but a string or null
  // in it is a ShapeError naming the column and row.
  const encodeStrings = (field, values) => {
    const dict = [];
    const index = new Map();
    const codeOf = (v, i) => {
      if (v === null) return -1;
      if (typeof v !== "string") {
        throw new ShapeError(`${OUT}.${field}[${i}] is ${describe(v)}, not a string or null`);
      }
      if (!index.has(v)) index.set(v, dict.push(v) - 1);
      return index.get(v);
    };
    // Every index, holes included (a hole is undefined, and refused).
    const codes = new Int32Array(values.length);
    for (let i = 0; i < values.length; i++) codes[i] = codeOf(values[i], i);
    return { codes, dict };
  };

  // One column of the answer: `{ field, kind, values }`, `length` long.
  const column = (field, values, length) => {
    const typed = KINDS.find(([Type]) => Object.getPrototypeOf(values ?? {}) === Type.prototype);
    if (!typed && !Array.isArray(values)) {
      throw new ShapeError(
        `${OUT}.${field} is ${describe(values)}; a world column is a Float64Array, Int32Array, ` +
          "Uint8Array or string[]",
      );
    }
    if (values.length !== length) {
      throw new ShapeError(
        `${OUT}.${field} has ${values.length} values; the frame's length is ${length}`,
      );
    }
    if (typed) return { field, kind: typed[1], values };
    return { field, kind: "dict", ...encodeStrings(field, values) };
  };

  const columnsOf = (result) => {
    if (!isPlainObject(result)) {
      throw new ShapeError(`the export returned ${describe(result)}, not a frame`);
    }
    const length = result.length;
    if (!Number.isInteger(length) || length < 0) {
      throw new ShapeError(`the frame's length is ${describe(length)}, not a whole number of rows`);
    }
    const fields = Object.keys(result).filter((k) => k !== "length");
    return { length, columns: fields.map((field) => column(field, result[field], length)) };
  };

  const sizeOf = (kind, length) => (kind === "u8" ? Math.ceil(length / 4) * 4 : length * 4);

  // One typed column into `buffer` at `at`, and its header span.
  const packOne = (buffer, at, length, { kind, values, codes, dict }) => {
    if (kind === "u8") new Uint8Array(buffer, at, length).set(values);
    else new Int32Array(buffer, at, length).set(kind === "i32" ? values : codes);
    const span = { dtype: kind, byte_offset: at, len: length };
    if (kind === "dict" && dict.length > 0) span.dict = dict;
    return span;
  };

  // The typed columns into `buffer` from `start`, and their header spans.
  const packTyped = (buffer, start, typed, length) => {
    const spans = Object.create(null);
    let at = start;
    for (const c of typed) {
      spans[c.field] = packOne(buffer, at, length, c);
      at += sizeOf(c.kind, length);
    }
    return spans;
  };

  const answer = (result) => {
    const { length, columns } = columnsOf(result);
    const f64s = columns.filter((c) => c.kind === "f64");
    const typed = columns.filter((c) => c.kind !== "f64");
    const f64Bytes = f64s.length * length * 8;
    const total = typed.reduce((n, c) => n + sizeOf(c.kind, length), f64Bytes);
    const buffer = new ArrayBuffer(total);
    // Null-prototype maps, so a column named `__proto__` reaches the host's
    // name check instead of vanishing.
    const header = { length, columns: Object.create(null) };
    if (f64s.length > 0) {
      const out = new Float64Array(buffer, 0, f64s.length * length);
      header.columns[OUT] = Object.create(null);
      f64s.forEach(({ field, values }, i) => {
        out.set(values, i * length);
        header.columns[OUT][field] = [i * length, length];
      });
    }
    if (typed.length > 0) header.typed = { [OUT]: packTyped(buffer, f64Bytes, typed, length) };
    try {
      op_decision_return(JSON.stringify(header), new Uint8Array(buffer));
    } catch (e) {
      throw new ShapeError(String(e && e.message));
    }
    return { kind: "ok" };
  };

  return Object.freeze({ exportOf, call, answer });
})
