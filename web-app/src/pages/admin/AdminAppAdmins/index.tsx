import { ShieldCheckIcon } from "@phosphor-icons/react";
import { useState } from "react";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle
} from "@/components/ui/shadcn/alert-dialog";
import { Card, CardContent } from "@/components/ui/shadcn/card";
import { Table, TableBody, TableHead, TableHeader, TableRow } from "@/components/ui/shadcn/table";
import { useAppAdmins, useRemoveAppAdmin } from "@/hooks/api/access/useAppAdmins";
import { useDelegationBound } from "@/hooks/api/access/useDelegationBound";
import type { AppAdmin } from "@/types/access";
import { AdminAsync } from "../components/AdminAsync";
import { AdminEmptyState } from "../components/AdminEmptyState";
import { AdminPage } from "../components/AdminPage";
import { AppAdminRow } from "./components/AppAdminRow";
import { GrantForm } from "./components/GrantForm";

/**
 * `/admin/app-admins` — management of **platform grants**.
 *
 * A grant is `(role × scope)`: which capabilities, over which organizations.
 * `Global Admin` reaches the whole console; `App Operator`
 * ships and develops custom apps and holds nothing else — no org deletion, member
 * management, or infrastructure.
 *
 * Open to anyone holding `manage_platform_grants` (the Owner, and Global Admins),
 * then bounded **per row**: a write is admissible only against a grant strictly
 * weaker than the writer's own, so nobody can widen themselves and only the Owner
 * can mint a peer. Rows the caller may not write arrive with `can_manage: false`
 * and stay listed, with a "Read-only" note where the controls would be — knowing who
 * holds staff standing is the point of this page. See `internal-docs/roles-and-authorization.md`.
 *
 * Replaces the env-var allow-list (now `OXY_GLOBAL_ADMINS`, formerly
 * `OXY_APP_ADMINS`), which can only ever seed an unbounded Global Admin. On
 * first boot the server seeds existing env entries; from then on this page is
 * the source of truth.
 */
export default function AdminAppAdmins() {
  // Deliberately the whole query, not `data: admins = []`: that default made a failed
  // fetch render as "No staff access granted yet." — a page where an empty table is a
  // claim that nobody holds platform standing.
  const appAdmins = useAppAdmins();
  const bound = useDelegationBound();
  const remove = useRemoveAppAdmin();
  const [pendingDelete, setPendingDelete] = useState<AppAdmin | null>(null);
  // The row the form is editing. The table had no edit affordance at all, so changing
  // someone's role meant retyping their address into a form captioned "Grant access" —
  // a replace that reads as an add.
  //
  // `editNonce` REMOUNTS the form on every Edit press. Passing the row down and letting
  // an effect sync it looked equivalent and wasn't: pressing Edit twice on the same row
  // hands React the identical object, so the state update bails, the effect's deps never
  // change, and locally-typed edits survive a re-open. A key makes "open this row" mean
  // "start from what is stored", which is the only reading that isn't a trap.
  //
  // BOTH transitions bump the nonce. Opening without closing was the trap: clearing
  // `editing` alone removes the edit framing (and the Cancel button) while every field
  // still holds the cancelled row — leaving a destructive red "Replace grant" aimed at
  // someone the operator just declined to edit, one Enter away. Now leaving edit mode
  // remounts with `editing === undefined`, which IS the empty form, so there is no
  // separate reset path to keep in sync.
  const [editing, setEditing] = useState<AppAdmin | undefined>(undefined);
  const [editNonce, setEditNonce] = useState(0);
  const openEditor = (admin: AppAdmin) => {
    setEditing(admin);
    setEditNonce((n) => n + 1);
  };
  const closeEditor = () => {
    setEditing(undefined);
    setEditNonce((n) => n + 1);
  };

  const confirmDelete = () => {
    if (!pendingDelete) return;
    remove.mutate(pendingDelete.id, {
      onSettled: () => setPendingDelete(null)
    });
  };

  return (
    // `space-y-0`: the GrantForm card carries its own `mb-6`, so the kit's rhythm
    // would stack on top of it.
    <AdminPage
      width='wide'
      bodyClassName='space-y-0'
      description='Each grant is a role plus the organizations it reaches.'
      info='You can issue a grant weaker than your own, never one equal to it, so a grant can never widen itself. Only a Global Owner can add another Global Admin.'
      data-testid='admin-app-admins'
    >
      <GrantForm key={editNonce} editing={editing} onCancel={closeEditor} bound={bound} />

      <AdminAsync
        query={appAdmins}
        noun='staff access'
        rows={4}
        isEmpty={(rows) => rows.length === 0}
        empty={
          <AdminEmptyState
            icon={ShieldCheckIcon}
            title='No staff access granted yet.'
            description='Grant one above to let someone into the admin console.'
          />
        }
      >
        {(admins) => (
          <Card>
            <CardContent className='p-0'>
              <Table>
                <TableHeader>
                  <TableRow>
                    <TableHead>Email</TableHead>
                    <TableHead>Role</TableHead>
                    <TableHead>Reaches</TableHead>
                    <TableHead>Source</TableHead>
                    <TableHead>Added</TableHead>
                    <TableHead>Changed</TableHead>
                    <TableHead>
                      <span className='sr-only'>Actions</span>
                    </TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {admins.map((admin) => (
                    <AppAdminRow
                      key={admin.id}
                      admin={admin}
                      isYou={bound.own?.id === admin.id}
                      onEdit={() => openEditor(admin)}
                      onRemove={() => setPendingDelete(admin)}
                    />
                  ))}
                </TableBody>
              </Table>
            </CardContent>
          </Card>
        )}
      </AdminAsync>

      <AlertDialog
        open={pendingDelete !== null}
        onOpenChange={(open) => {
          if (!open && !remove.isPending) setPendingDelete(null);
        }}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Revoke staff access?</AlertDialogTitle>
            <AlertDialogDescription>
              {pendingDelete?.email} will lose every capability this grant carries, and the
              organizations it reached. Re-grant them anytime.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel disabled={remove.isPending}>Cancel</AlertDialogCancel>
            <AlertDialogAction
              disabled={remove.isPending}
              onClick={(event) => {
                event.preventDefault();
                confirmDelete();
              }}
            >
              {remove.isPending ? "Removing…" : "Remove"}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </AdminPage>
  );
}
