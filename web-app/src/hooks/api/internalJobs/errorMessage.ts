import { isAxiosError } from "axios";

/** The server's `{ error, message? }` body, else the transport's message, else `fallback`. */
export function internalJobsErrorMessage(error: unknown, fallback: string): string {
  if (isAxiosError<{ error?: string; message?: string }>(error)) {
    return error.response?.data?.message ?? error.message;
  }
  return error instanceof Error ? error.message : fallback;
}

/** The `error` code of a `{ error: string }` body (`not_live`, `already_paused`…), if any. */
export function internalJobsErrorCode(error: unknown): string | null {
  return isAxiosError<{ error?: string }>(error) ? (error.response?.data?.error ?? null) : null;
}
