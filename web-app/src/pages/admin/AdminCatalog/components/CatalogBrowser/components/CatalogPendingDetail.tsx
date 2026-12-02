import { ArrowSquareOutIcon } from "@phosphor-icons/react";
import { Link } from "react-router-dom";
import { toast } from "sonner";
import { Button } from "@/components/ui/shadcn/button";
import { useCatalogActions } from "@/hooks/api/catalog/useCatalog";
import ROUTES from "@/libs/utils/routes";
import type { CatalogEntry, CatalogOrgRef } from "@/services/api/catalog";

/** What each reason means, in one sentence an operator can act on. */
const WHY: Record<CatalogOrgRef["reason"], (entry: CatalogEntry) => string> = {
  pending: () => "The next sweep installs it.",
  no_workspace: () => "This org has no workspace to install into yet.",
  slug_taken: (entry) => `Another app in this org already uses the slug ${entry.slug}.`
};

/**
 * An org a default app has not reached, and why.
 *
 * Only `pending` offers Install: it is the one reason an install now would succeed, and
 * it saves waiting for the sweep. The other two are facts about the org that an install
 * from here cannot change, so a button there would be a way to read an error.
 *
 * On success the org stops being "not installed" and its row's id changes to the new
 * install's, so the caller moves the selection there; left alone, the refetched list no
 * longer holds this pending id and the pane would claim the install was removed.
 */
export const CatalogPendingDetail = ({
  entry,
  org,
  onInstalled
}: {
  entry: CatalogEntry;
  org: CatalogOrgRef;
  onInstalled: (installId: string) => void;
}) => {
  const actions = useCatalogActions();
  return (
    <div className='flex min-w-0 flex-col gap-3' data-testid='admin-catalog-pending-detail'>
      <div className='flex items-center justify-between gap-2'>
        <h2 className='truncate font-semibold text-md'>{org.org_slug}</h2>
        <Link
          to={ROUTES.ADMIN.ORG_DETAIL(org.org_id)}
          className='inline-flex shrink-0 items-center gap-1 text-muted-foreground text-xs hover:text-foreground hover:underline'
          data-testid='admin-catalog-pending-detail-org-link'
        >
          Organization
          <ArrowSquareOutIcon className='size-3' aria-hidden />
        </Link>
      </div>
      <p
        className='text-muted-foreground text-xs'
        data-testid='admin-catalog-pending-detail-reason'
      >
        {entry.name} is not installed here. {WHY[org.reason](entry)}
      </p>
      {org.reason === "pending" && (
        <div>
          <Button
            size='sm'
            variant='outline'
            disabled={actions.install.isPending}
            data-testid='admin-catalog-pending-detail-install'
            onClick={() =>
              actions.install.mutate(
                { appId: entry.app_id, orgId: org.org_id },
                {
                  onSuccess: (row) => {
                    toast.success(`Installed in ${row.org_slug}.`);
                    onInstalled(row.install_id);
                  },
                  onError: (err) =>
                    toast.error(err instanceof Error ? err.message : "Could not install.")
                }
              )
            }
          >
            Install now
          </Button>
        </div>
      )}
    </div>
  );
};
