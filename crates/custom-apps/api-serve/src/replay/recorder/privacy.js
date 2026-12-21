// Part of the session recorder (`recorder.js`; assembled by `replay::script`):
// what it hides, on the device, before anything is sent.
//
//   - rrweb's options: every input value masked (`input: true` matches by tag
//     name, so hidden, file and unknown types are masked too), text inside the
//     mask selectors and any contenteditable replaced with `*`, blocked
//     elements left out.
//   - `scrub`, on every event before it is buffered: rrweb never masks a radio
//     or checkbox VALUE, so their `value` attribute and the text of their input
//     events are blanked (which one is checked stays visible). Inside a masked
//     element only structural attributes survive (`ALLOWED`); an `href` and an
//     embedded frame's address (`rr_src`) keep their scheme, a `style` loses
//     its `url(...)`s (the rest of it, custom properties included, is kept, as
//     layout), and everything else (`value`, `src`, `alt`, `title`, `aria-*`,
//     `data-*`) is blanked.
//   - `cut`, which shortens text by code point, so a cut never leaves half an
//     emoji the server cannot parse.
function oxyReplayPrivacy(ctx) {
  var insights = ctx.app.insights;
  var EDITABLE = '[contenteditable]:not([contenteditable="false"])';
  /** Attributes that say nothing a person typed or read, kept inside a mask.
   *  SVG drawing attributes too: blanking them would erase every icon. */
  var ALLOWED = {};
  ("id class style type role tabindex disabled hidden width height _cssText " +
    "d viewBox fill stroke stroke-width stroke-linecap stroke-linejoin points x y cx cy r rx ry " +
    "x1 y1 x2 y2 transform xmlns preserveAspectRatio fill-rule clip-rule")
    .split(" ")
    .forEach(function (name) {
      ALLOWED[name] = 1;
    });

  /** Keep only selectors this browser can parse: one bad selector would
   *  otherwise throw on every node rrweb tests it against. */
  function selectorList(list, extra) {
    var ok = [extra];
    (list || []).forEach(function (s) {
      try {
        document.querySelector(s);
        ok.push(s);
      } catch (e) {
        /* dropped */
      }
    });
    return ok.join(",");
  }

  var maskText = selectorList(insights.mask, "[data-oxy-mask]," + EDITABLE);
  var maskAll = ".oxy-mask," + maskText;
  var blockSelector = selectorList(insights.block, "[data-oxy-block]");
  var leftOut = ".oxy-ignore,.oxy-block," + blockSelector;

  /** rrweb's privacy options. */
  function options() {
    return {
      maskInputOptions: {
        input: true, textarea: true, select: true, password: true, color: true, date: true,
        "datetime-local": true, email: true, month: true, number: true, range: true,
        search: true, tel: true, text: true, time: true, url: true, week: true
      },
      maskTextClass: "oxy-mask",
      maskTextSelector: maskText,
      blockClass: "oxy-block",
      blockSelector: blockSelector,
      ignoreClass: "oxy-ignore"
    };
  }

  /** `text` cut to `n` code points. Never more than 2n code units are split,
   *  so a multi-megabyte message costs no more than a short one; a surrogate
   *  half the slice leaves falls past code point n. */
  function cut(text, n) {
    return Array.from(String(text).slice(0, n * 2))
      .slice(0, n)
      .join("");
  }

  /** Is `el` inside (or) a masked element? */
  function masked(el) {
    return !!(el && el.closest && el.closest(maskAll));
  }

  /** Is `el` inside an element the recording leaves out (block or ignore)? */
  function leftOutOf(el) {
    return !!(el && el.closest && el.closest(leftOut));
  }

  var URL_IN_CSS = /url\(\s*(?:"[^"]*"|'[^']*'|[^)]*)\s*\)/gi;

  /** Does a `style` (serialized text, or a mutation's `{ property: value }`
   *  diff) name a URL, such as an avatar's `background-image`? */
  function styleHasUrl(value) {
    return /url\(/i.test(typeof value === "string" ? value : JSON.stringify(value));
  }

  /** May `name` (with `value`) pass inside a mask as it is? rrweb's own `rr_*`
   *  attributes say how to replay an element, except `rr_src`, an embedded
   *  frame's whole address, and `rr_dataURL`, an image's pixels. */
  function allowed(name, value) {
    if (name === "style") return !styleHasUrl(value);
    if (name === "rr_src" || name === "rr_dataURL") return false;
    return ALLOWED[name] === 1 || name.indexOf("rr_") === 0 || name.indexOf("data-oxy-") === 0;
  }

  /** An `href` reduced to its scheme (`tel:`, `https:`), or `#`. */
  function hrefShape(value) {
    var m = /^\s*([a-z][a-z0-9+.-]*:)/i.exec(String(value));
    return m ? m[1] : "#";
  }

  /** A `style` with every `url(...)` replaced by `none`. A mutation's diff
   *  maps a property to its value, `[value, priority]`, or `false`. */
  function styleShape(value) {
    var strip = function (css) {
      return typeof css === "string" ? css.replace(URL_IN_CSS, "none") : css;
    };
    if (typeof value === "string") return strip(value);
    var out = {};
    Object.keys(value).forEach(function (prop) {
      var v = value[prop];
      out[prop] = Array.isArray(v) ? [strip(v[0]), v[1]] : strip(v);
    });
    return out;
  }

  function maskedValue(name, value) {
    if (name === "href" || name === "rr_src") return hrefShape(value);
    if (name === "style") return styleShape(value);
    return "";
  }

  /** Blank what `attrs` must not carry inside a mask. A mutation's removed
   *  attribute (null) stays removed. */
  function blankMasked(attrs) {
    Object.keys(attrs).forEach(function (name) {
      if (attrs[name] === null || allowed(name, attrs[name])) return;
      attrs[name] = maskedValue(name, attrs[name]);
    });
  }

  function isChoice(tag, type) {
    return tag === "input" && (type === "radio" || type === "checkbox");
  }

  /** Does every attribute pass without looking at the element? */
  function plain(attrs) {
    for (var name in attrs) if (!allowed(name, attrs[name])) return false;
    return true;
  }

  function nodeOf(id) {
    return ctx.record.mirror.getNode(id);
  }

  /** A radio's or checkbox's `value` attribute, blanked. `tag` is known for a
   *  serialized element and null for a mutation, whose element is looked up. */
  function blankChoiceValue(id, attrs, tag) {
    if (attrs.value === undefined || attrs.value === null) return;
    var type = attrs.type;
    if (!tag) {
      var el = nodeOf(id);
      tag = el && el.tagName ? el.tagName.toLowerCase() : "";
      type = el && el.type;
    }
    if (isChoice(tag, type)) attrs.value = "";
  }

  /** Scrub one element's attributes. The live element is looked up only when
   *  an attribute outside `ALLOWED` makes the mask matter (most carry none). */
  function scrubAttrs(id, attrs, tag) {
    if (!attrs) return;
    blankChoiceValue(id, attrs, tag);
    if (!plain(attrs) && masked(nodeOf(id))) blankMasked(attrs);
  }

  /** Every element of a serialized subtree (a snapshot, or an added node). */
  function scrubTree(node) {
    if (!node) return;
    if (node.type === 2) scrubAttrs(node.id, node.attributes, node.tagName);
    (node.childNodes || []).forEach(scrubTree);
  }

  function scrubMutation(data) {
    (data.adds || []).forEach(function (add) {
      scrubTree(add.node);
    });
    (data.attributes || []).forEach(function (change) {
      scrubAttrs(change.id, change.attributes, null);
    });
  }

  /** A radio's or checkbox's input event carries its value: blank it. */
  function scrubInput(data) {
    var el = nodeOf(data.id);
    if (el && isChoice(el.tagName.toLowerCase(), el.type)) data.text = "";
  }

  /** Scrub `event` in place before it is kept. Never throws. */
  function scrub(event) {
    try {
      if (event.type === 2) scrubTree(event.data.node);
      else if (event.type === 3 && event.data.source === 0) scrubMutation(event.data);
      else if (event.type === 3 && event.data.source === 5) scrubInput(event.data);
    } catch (e) {
      /* an event left as rrweb made it */
    }
  }

  return { options: options, scrub: scrub, cut: cut, masked: masked, leftOut: leftOutOf };
}
