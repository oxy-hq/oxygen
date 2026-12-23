// `mail` on a function: the refusals of the platform's publish check, in its
// words, so `oxyc validate` says what publish would. The shapes (`mail` is an
// object, `allowFrom` an array of strings) are the schema's; this says what the
// schema cannot: one mail function per app, `storage.read` beside it, and the
// `allowFrom` list's size and entries.
//
// What `mail` refuses beside `readOnly` and `access` is said where those are
// checked (`manifest-read-plane-rule.ts`, `manifest-access-rule.ts`).
//
// No imports beyond the issue type: shared by the loader, `oxyc` and the Vite
// plugin.

import type { ManifestIssue } from "./manifest-validate";

/**
 * `functions.<name>.mail`: receive inbound email. A message sent to the app's
 * address (`<org>--<app>@<mail domain>`) starts the function, with the message
 * handed over as storage keys (see `OxyMailInput`, `mailFromRequest`). The app
 * whose slug is `inbox` also gets the org's own address, `<org>@<mail domain>`.
 *
 * Like `webhook`, a surface of its own; the platform checks the sender before
 * the function runs. At most one function per app declares it, it must declare
 * `storage.read`, and it is not allowed beside `readOnly` or `access`.
 */
export interface OxyAppMailManifest {
  /**
   * Senders accepted beyond org members: at most 50 entries, each an exact
   * address (`ap@vendor.example`) or `*@domain` (`*@costco.com`), compared
   * lower-case. Mail from anyone else is held for an admin, not delivered.
   * Omit it and only org members may send.
   */
  allowFrom?: string[];
}

/** The most `allowFrom` entries. */
export const MAIL_ALLOW_FROM_MAX = 50;

const isRec = (v: unknown): v is Record<string, unknown> =>
  typeof v === "object" && v !== null && !Array.isArray(v);

const DOMAIN = "[^\\s@*.]+(?:\\.[^\\s@*.]+)+";
/** An exact address (`ap@vendor.example`) or `*@domain`. */
const ALLOW_ENTRY = new RegExp(`^(?:[^\\s@*]+|\\*)@${DOMAIN}$`);

/** What the publish check adds to every `allowFrom` refusal. */
const ALLOW_FIX = `List at most ${MAIL_ALLOW_FROM_MAX} senders, each an address (ap@vendor.example) or a whole domain (*@vendor.example).`;

const present = (v: unknown): boolean => v !== undefined && v !== null;

function allowFromIssues(name: string, mail: Record<string, unknown>): ManifestIssue[] {
  const list = mail.allowFrom;
  if (!Array.isArray(list)) return [];
  const out: ManifestIssue[] = [];
  const base = `functions.${name}.mail.allowFrom`;
  if (list.length > MAIL_ALLOW_FROM_MAX) {
    out.push({
      level: "error",
      path: base,
      message: `functions.${name}.mail.allowFrom has ${list.length} entries; the most is ${MAIL_ALLOW_FROM_MAX}. ${ALLOW_FIX}`
    });
  }
  list.forEach((entry, i) => {
    if (typeof entry === "string" && ALLOW_ENTRY.test(entry)) return;
    out.push({
      level: "error",
      path: `${base}.${i}`,
      message:
        typeof entry === "string"
          ? `functions.${name}.mail.allowFrom entry ${JSON.stringify(entry)} is neither an address nor *@domain. ${ALLOW_FIX}`
          : `functions.${name}.mail.allowFrom must hold only strings. ${ALLOW_FIX}`
    });
  });
  return out;
}

/** Mail issues for every function of a raw manifest. Never throws. */
export function mailRule(raw: Record<string, unknown>): ManifestIssue[] {
  if (!isRec(raw.functions)) return [];
  const out: ManifestIssue[] = [];
  let first: string | undefined;
  for (const [name, fn] of Object.entries(raw.functions)) {
    if (!isRec(fn) || !present(fn.mail)) continue;
    const path = `functions.${name}.mail`;
    if (first !== undefined) {
      out.push({
        level: "error",
        path,
        message: `Functions ${JSON.stringify(first)} and ${JSON.stringify(name)} both declare mail. An app's address reaches one function. Keep mail on one of them and have it hand the message on, or delete functions.${name}.mail.`
      });
    } else {
      first = name;
    }
    const storage = isRec(fn.storage) ? fn.storage : {};
    if (storage.read !== true) {
      out.push({
        level: "error",
        path: `functions.${name}.storage.read`,
        message: `Function ${JSON.stringify(name)} declares mail without storage.read. A message reaches the function as storage keys (its body and attachments), which it reads with ctx.storage. Add "storage": { "read": true } to functions.${name}.`
      });
    }
    if (isRec(fn.mail)) out.push(...allowFromIssues(name, fn.mail));
  }
  return out;
}
