import { apiErrorCode } from "@/libs/apiError";
import { ADMIN_TONE } from "@/pages/admin/components/adminTone";
import { kindInfo, type TokenKindId } from "../tokenRows";
import { AREA } from "./tokensArea";

const REFUSALS: Record<TokenKindId, (error: unknown) => string> = {
  publish: () => "App publish tokens are not shown.",
  sandbox: () =>
    "Sandbox agent tokens are not shown: listing every staff member’s needs the operate_platform capability.",
  standing: (error) =>
    apiErrorCode(error) === "unbounded_grant_required"
      ? "Staff & partner tokens are not shown: they work across every organization, and your staff access is limited to some."
      : apiErrorCode(error) === "session_required"
        ? "Staff & partner tokens are not shown: this list needs a browser sign-in, not a session opened from an API token."
        : "Staff & partner tokens are not shown: listing them needs the manage_platform_grants capability."
};

export interface TokenSource {
  id: TokenKindId;
  query: { error: unknown; refetch: () => unknown };
}

/**
 * What the list leaves out, said above it: a kind the server refused this viewer, and a kind
 * that failed to load. Under a 350-row table the caveat was read last, after the operator had
 * already concluded the list was everything.
 */
export function TokenSourceNotes({
  refused,
  broken
}: {
  refused: TokenSource[];
  broken: TokenSource[];
}) {
  if (refused.length === 0 && broken.length === 0) return null;
  return (
    <ul className='space-y-0.5 text-xs' data-testid={`${AREA}-notes`}>
      {refused.map((s) => (
        <li key={s.id} className='text-muted-foreground' data-testid={`${AREA}-refused-${s.id}`}>
          {REFUSALS[s.id](s.query.error)}
        </li>
      ))}
      {broken.map((s) => (
        <li key={s.id} className={ADMIN_TONE.warn.text} data-testid={`${AREA}-broken-${s.id}`}>
          Couldn’t load {kindInfo(s.id).label.toLowerCase()} tokens.{" "}
          <button
            type='button'
            className='font-medium underline-offset-2 hover:underline'
            onClick={() => s.query.refetch()}
          >
            Retry
          </button>
        </li>
      ))}
    </ul>
  );
}
