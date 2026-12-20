import { relativeTime } from "@/pages/admin/utils";
import type { UserAccess } from "@/types/accessControl";
import { AccessRow } from "./AccessRow";

/** Crew sign-ins: a PIN holder, not an org member. */
const FrontlineRows = ({ access }: { access: UserAccess }) => {
  const frontline = access.frontline ?? [];
  if (frontline.length === 0) return null;
  return (
    <AccessRow label='Frontline' data-testid='admin-user-access-frontline'>
      <ul className='space-y-0.5'>
        {frontline.map((f) => (
          <li key={f.org_id}>
            <span className='font-medium'>{f.org_name}</span>
            <span className='text-muted-foreground'>
              {" · "}
              {f.status}
              {(f.apps ?? []).length > 0
                ? ` · ${(f.apps ?? []).map((a) => a.name).join(", ")}`
                : ""}
            </span>
          </li>
        ))}
      </ul>
    </AccessRow>
  );
};

/** API tokens: how many, how many live, and when one was last used. */
const TokenRows = ({ access }: { access: UserAccess }) => {
  const tokens = access.tokens;
  if (!tokens || tokens.total === 0) return null;
  return (
    <AccessRow label='Tokens' data-testid='admin-user-access-tokens'>
      {tokens.live} live of {tokens.total}
      {tokens.platform ? ` · ${tokens.platform} platform` : ""}
      {tokens.partner ? ` · ${tokens.partner} partner` : ""}
      <span className='text-muted-foreground'>
        {" · last used "}
        {tokens.last_used_at ? relativeTime(tokens.last_used_at) : "never"}
      </span>
    </AccessRow>
  );
};

/** Orgs they are acting in as staff right now. */
const AssumeRows = ({ access }: { access: UserAccess }) => {
  const assume = access.assume ?? [];
  if (assume.length === 0) return null;
  return (
    <AccessRow label='Acting as owner' data-testid='admin-user-access-assume'>
      <ul className='space-y-0.5'>
        {assume.map((s) => (
          <li key={`${s.org_id}-${s.started_at}`}>
            <span className='font-medium'>{s.org_name}</span>
            <span className='text-muted-foreground'>
              {" · until "}
              {new Date(s.expires_at).toLocaleTimeString()}
            </span>
          </li>
        ))}
      </ul>
    </AccessRow>
  );
};

/** Frontline, tokens and live assume sessions; each only when there is something to say. */
export const OtherAccessBlock = ({ access }: { access: UserAccess }) => (
  <>
    <FrontlineRows access={access} />
    <TokenRows access={access} />
    <AssumeRows access={access} />
  </>
);
