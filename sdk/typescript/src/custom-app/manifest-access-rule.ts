// `access` on a function: what the platform's publish check refuses beside it,
// so `oxyc validate` says what publish would. The value itself (`"admin"` only)
// is the schema's.
//
// No imports beyond the issue type: shared by the loader, `oxyc` and the Vite
// plugin.

import type { ManifestIssue } from "./manifest-validate";

const isRec = (v: unknown): v is Record<string, unknown> =>
  typeof v === "object" && v !== null && !Array.isArray(v);

/**
 * `access` gates the route, so the platform refuses it at publish beside the three
 * doors it would not hold at: a `webhook` (a provider has no app role), a `mail`
 * (a sender has none either), and
 * `callable: true` (a call or send from another app runs the function as the
 * person behind it, with their own role). The value itself (`"admin"` only) is
 * the schema's.
 */
export function accessRule(raw: Record<string, unknown>): ManifestIssue[] {
  if (!isRec(raw.functions)) return [];
  const out: ManifestIssue[] = [];
  for (const [name, fn] of Object.entries(raw.functions)) {
    if (!isRec(fn) || fn.access === undefined || fn.access === null) continue;
    const path = `functions.${name}.access`;
    if (fn.webhook !== undefined && fn.webhook !== null) {
      out.push({
        level: "error",
        path,
        message: `function ${JSON.stringify(name)} declares \`access\` and a \`webhook\`: a provider has no app role, so the pair is refused; move the webhook to its own function`
      });
    } else if (fn.mail !== undefined && fn.mail !== null) {
      out.push({
        level: "error",
        path,
        message: `Function ${JSON.stringify(name)} declares access and mail. A message is sent by someone outside the app, not a person the app resolved a role for, so an access gate would apply to no one. Delete functions.${name}.access, or move the mail handler to its own function: the sender policy (org members and allowFrom) is its gate.`
      });
    } else if (fn.callable === true) {
      out.push({
        level: "error",
        path,
        message: `function ${JSON.stringify(name)} declares \`access\` and \`callable\`: a call from another app runs it as the person behind the call, so the pair is refused; check ctx.user.appRole in the function, or move what other apps call to its own function`
      });
    }
  }
  return out;
}
