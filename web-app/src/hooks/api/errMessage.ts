import { isAxiosError } from "axios";

/**
 * Best available error message for a mutation's onError toast.
 *
 * Handles the bodies a handler can return: a JSON `{ message }` envelope (the shape
 * `api_err` produces, sometimes beside an `error` code), a JSON `{ error }` holding the
 * whole sentence (the session-insight routes' `error_response`), a **plain-string**
 * body (a provision handler, or a proxy / SPA catch-all that returns non-JSON — where
 * a naive read falls back to "Request failed with status code N"), and a non-axios
 * `Error`. Falls back to `fallback` otherwise.
 *
 * One copy so the many custom-app / access / onboarding mutations that surface
 * server errors can't each drift into a subtly weaker version.
 */
export function errMessage(err: unknown, fallback: string): string {
  if (isAxiosError(err)) {
    const data: unknown = err.response?.data;
    if (typeof data === "string" && data) return data;
    return serverWords(data) ?? err.message;
  }
  return err instanceof Error ? err.message : fallback;
}

/** `message` when the body has one; else `error`, when that is a sentence, not an object. */
function serverWords(data: unknown): string | null {
  if (typeof data !== "object" || data === null) return null;
  const { message, error } = data as { message?: unknown; error?: unknown };
  if (typeof message === "string" && message) return message;
  return typeof error === "string" && error ? error : null;
}
