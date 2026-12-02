import { BuildingsIcon, HandshakeIcon, ShieldWarningIcon } from "@phosphor-icons/react";
import { AssumeRoleDialog } from "@/components/admin/AssumeRoleDialog";
import { CommandGroup, CommandItem, CommandSeparator } from "@/components/ui/shadcn/command";
import ROUTES from "@/libs/utils/routes";
import type { AdminOrgMeta } from "@/services/api/adminTenants";
import { actAsOrder } from "./paletteOrgMatch";

/** The palette's Organizations group: Enter opens the org's admin record. */
const PaletteOrgs = ({
  orgs,
  go
}: {
  orgs: readonly AdminOrgMeta[];
  go: (path: string) => void;
}) =>
  orgs.length === 0 ? null : (
    <>
      <CommandGroup heading='Organizations'>
        {orgs.map((org) => (
          <CommandItem
            key={`org-${org.id}`}
            value={`org ${org.name} ${org.slug} ${org.owner_email ?? ""}`}
            onSelect={() => go(ROUTES.ADMIN.ORG_DETAIL(org.id))}
          >
            {org.is_partner ? (
              <HandshakeIcon className='size-4 text-primary' />
            ) : (
              <BuildingsIcon className='size-4 text-muted-foreground' />
            )}
            <span className='flex-1 truncate'>{org.name}</span>
            <span className='font-mono text-muted-foreground text-xs'>/{org.slug}</span>
            <span className='hidden text-muted-foreground text-xs tabular-nums sm:inline'>
              {org.member_count} mbr · {org.workspace_count} ws
            </span>
          </CommandItem>
        ))}
      </CommandGroup>
      <CommandSeparator />
    </>
  );

/**
 * "Act as <org>…" for every org result, best match first (`actAsOrder`), once something
 * is typed.
 *
 * Acting as a tenant is an identity change, so it is never a button inside a result row:
 * one stray click on a row's trailing edge, and a nested control inside an option that a
 * screen reader cannot reach. The item opens the dialog that states the session's reach
 * and asks for a reason.
 */
const PaletteActAs = ({
  orgs,
  query,
  onAct
}: {
  orgs: readonly AdminOrgMeta[];
  query: string;
  onAct: (org: { id: string; name: string }) => void;
}) => {
  const ranked = actAsOrder(orgs, query);
  if (ranked.length === 0) return null;
  return (
    <>
      <CommandGroup heading='Actions'>
        {ranked.map((org) => (
          <CommandItem
            key={`act-${org.id}`}
            value={`act as ${org.name} ${org.slug}`}
            onSelect={() => onAct({ id: org.id, name: org.name })}
            data-testid={`admin-palette-act-as-${org.slug}`}
          >
            <ShieldWarningIcon className='size-4 text-muted-foreground' />
            <span className='flex-1 truncate'>Act as {org.name}…</span>
            <span className='hidden text-muted-foreground text-xs sm:inline'>
              60-min owner session, reason required
            </span>
          </CommandItem>
        ))}
      </CommandGroup>
      <CommandSeparator />
    </>
  );
};

type ActOn = { id: string; name: string };

/** Organizations, then (once something is typed) the one "Act as" action. */
export const PaletteOrgGroups = ({
  orgs,
  query,
  go,
  onAct
}: {
  orgs: readonly AdminOrgMeta[];
  query: string;
  go: (path: string) => void;
  onAct: (org: ActOn) => void;
}) => (
  <>
    <PaletteOrgs orgs={orgs} go={go} />
    <PaletteActAs orgs={orgs} query={query} onAct={onAct} />
  </>
);

/**
 * The reason-required assume dialog for the org the palette's "Act as" picked. It lives
 * outside the palette because the palette closes as the action is chosen.
 */
export const ActAsDialog = ({ org, onDone }: { org: ActOn | null; onDone: () => void }) =>
  org ? (
    <AssumeRoleDialog open onOpenChange={(o) => !o && onDone()} org={org} onStarted={onDone} />
  ) : null;
