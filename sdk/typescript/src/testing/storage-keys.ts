// The key rules of `ctx.storage`, as the host applies them, for the test
// context's storage fake. Pure: no state, no host-op recording.
//
// Mirrors the host's storage plane, by function name (this package is public, so
// no repository path is named): `sanitize_segment`, `normalize_in` and `validate_in`
// with their `StorageError` messages, `SILO_ROOT` and `Silo::prefix` (the oxy-shared
// storage module), and `list_prefix_in`, `DEFAULT_LIST_LIMIT` and `MAX_LIST_LIMIT`
// (the custom-apps storage core).
//
// The test context always runs as production, so its silo is
// `customer-app-storage/<app id>/`, with no `~<env>` part. A key a function
// holds is the FULL key: `put` and `getUploadUrl` return it, the read ops accept
// nothing else, and `list` returns it. An app that assumed a key equals the
// pathname it asked for passes against a fake that echoes the pathname and
// fails on the host.

/** The app id every test context's silo carries. A fixed UUID, so a key is stable across runs. */
export const TEST_APP_ID = "7e57ed00-0000-4000-8000-000000000001";

/** The host's `SILO_ROOT`. */
export const SILO_ROOT = "customer-app-storage/";

/** The production silo prefix of the test app: every key starts with it. */
export const SILO_PREFIX = `${SILO_ROOT}${TEST_APP_ID}/`;

/** The host's `DEFAULT_LIST_LIMIT` and `MAX_LIST_LIMIT`. */
export const DEFAULT_LIST_LIMIT = 100;
export const MAX_LIST_LIMIT = 1000;

/** The `StorageError` variants a key rule raises, each with the prefix its `Display` carries. */
const KIND_PREFIX = {
  denied: "storage access denied: ",
  invalid: "invalid storage request: ",
  conflict: "storage conflict: ",
  notFound: "storage object not found: "
} as const;

export type StorageRuleKind = keyof typeof KIND_PREFIX;

/**
 * A refusal of a key rule. `message` is the host's `StorageError::to_string()`;
 * the context adds the `ctx.storage: ` surface the isolate adds.
 */
export class StorageRuleError extends Error {
  readonly kind: StorageRuleKind;
  constructor(kind: StorageRuleKind, detail: string) {
    super(`${KIND_PREFIX[kind]}${detail}`);
    this.name = "StorageRuleError";
    this.kind = kind;
  }
}

/** `str::trim_start_matches('/')`. */
function stripLeadingSlashes(s: string): string {
  return s.replace(/^\/+/, "");
}

/** `Silo::relative`: the part of `key` after the silo prefix, or `null` for any other silo. */
function relativeToSilo(key: string): string | null {
  return key.startsWith(SILO_PREFIX) ? key.slice(SILO_PREFIX.length) : null;
}

/**
 * `sanitize_segment`: every code point outside `[A-Za-z0-9._-]` becomes `_`,
 * leading dots go, and the segment is cut to 120 characters. Per code point, as
 * Rust's `chars()` is, so an astral character is one `_`, not two.
 */
function sanitizeSegment(segment: string): string {
  const mapped = Array.from(segment)
    .map((c) => (/^[A-Za-z0-9._-]$/.test(c) ? c : "_"))
    .join("");
  return mapped.replace(/^\.+/, "").slice(0, 120);
}

function randomHex8(): string {
  return Array.from({ length: 8 }, () => Math.floor(Math.random() * 16).toString(16)).join("");
}

/**
 * `normalize_in`: a caller-chosen pathname to the full key inside the silo.
 * `addRandomSuffix` puts 8 lowercase hex characters before the last dot (after
 * its stem), or at the end of a name with none.
 */
export function normalizeKey(pathname: string, addRandomSuffix: boolean): string {
  const trimmed = stripLeadingSlashes(pathname.trim());
  // A key handed back as a pathname is accepted as it is.
  const relative = relativeToSilo(trimmed) ?? trimmed;
  if (relative === "") throw new StorageRuleError("invalid", "pathname must not be empty");
  const segments = relative
    .split("/")
    .filter((s) => s !== "" && s !== ".")
    .map(sanitizeSegment)
    .filter((s) => s !== "");
  if (segments.length === 0) {
    throw new StorageRuleError("invalid", `pathname '${pathname}' has no usable segments`);
  }
  if (addRandomSuffix) {
    const last = segments.pop() as string;
    const suffix = randomHex8();
    const dot = last.lastIndexOf(".");
    segments.push(
      dot > 0 ? `${last.slice(0, dot)}-${suffix}${last.slice(dot)}` : `${last}-${suffix}`
    );
  }
  return `${SILO_PREFIX}${segments.join("/")}`;
}

/** `validate_in`: a key handed back must sit inside the silo, with no traversal. */
export function validateKey(rawKey: string): string {
  const key = stripLeadingSlashes(rawKey.trim());
  const relative = relativeToSilo(key);
  if (relative === null) {
    throw new StorageRuleError("denied", `key '${key}' is outside this app's storage`);
  }
  if (relative.split("/").some((seg) => seg === ".." || seg === ".")) {
    throw new StorageRuleError("denied", `key '${key}' contains a path traversal`);
  }
  if (relative === "") throw new StorageRuleError("invalid", "key must name an object");
  return `${SILO_PREFIX}${relative}`;
}

/**
 * `list_prefix_in`: no prefix lists the whole silo; a prefix already starting
 * with the silo prefix is used as it is; any other goes under the silo.
 */
export function listPrefix(sub: string | undefined): string {
  const trimmed = sub?.trim() ?? "";
  if (trimmed === "") return SILO_PREFIX;
  const s = stripLeadingSlashes(trimmed);
  if (s.split("/").some((seg) => seg === "..")) {
    throw new StorageRuleError("denied", `list prefix '${s}' contains a path traversal`);
  }
  return `${SILO_PREFIX}${relativeToSilo(s) ?? s}`;
}

/** The page size `list` serves: the default when absent or not a whole number, clamped to 1..1000. */
export function listLimit(limit: unknown): number {
  const n =
    typeof limit === "number" && Number.isInteger(limit) && limit >= 0 ? limit : DEFAULT_LIST_LIMIT;
  return Math.min(Math.max(n, 1), MAX_LIST_LIMIT);
}
