import { useState } from "react";
import { toast } from "sonner";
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
import { Button } from "@/components/ui/shadcn/button";
import { Card, CardContent } from "@/components/ui/shadcn/card";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue
} from "@/components/ui/shadcn/select";
import { Switch } from "@/components/ui/shadcn/switch";
import { useCatalogActions } from "@/hooks/api/catalog/useCatalog";
import { useAdminOrgOptions } from "@/hooks/api/featureFlags";
import type { CatalogEntry } from "@/services/api/catalog";
import { countOf } from "../../utils";
import { NOT_INSTALLED_REASON } from "../catalogBrowserModel";
import { InstallTable } from "./InstallTable";

const failed = (what: string) => (err: unknown) =>
  toast.error(err instanceof Error ? err.message : `Could not ${what}.`);

/** One built-in app: its switches, its installs, and the orgs it has not reached. */
export function CatalogAppCard({ entry }: { entry: CatalogEntry }) {
  const actions = useCatalogActions();
  return (
    <Card data-testid={`catalog-app-${entry.slug}`}>
      <CardContent className='flex flex-col gap-4 p-4'>
        <div className='flex flex-wrap items-center justify-between gap-3'>
          <div>
            <div className='font-medium'>{entry.name}</div>
            <div className='text-muted-foreground text-xs'>
              {entry.slug} · from {entry.publisher_org_slug} ·{" "}
              {countOf(entry.installs_total ?? entry.installs.length, "install")}
            </div>
          </div>
          <div className='flex flex-wrap items-center gap-3'>
            <div className='flex items-center gap-2 text-xs'>
              <Switch
                id={`catalog-default-${entry.app_id}`}
                aria-label='Default'
                checked={entry.is_default}
                disabled={actions.setDefault.isPending}
                onCheckedChange={(on) =>
                  actions.setDefault.mutate(
                    { appId: entry.app_id, on },
                    { onError: failed("change the default") }
                  )
                }
              />
              <label htmlFor={`catalog-default-${entry.app_id}`}>Default</label>
            </div>
            <InstallIntoOrg entry={entry} />
            <RetireButton entry={entry} />
          </div>
        </div>
        <InstallTable entry={entry} />
        <NotInstalled entry={entry} />
      </CardContent>
    </Card>
  );
}

export function InstallIntoOrg({ entry }: { entry: CatalogEntry }) {
  const { orgs } = useAdminOrgOptions();
  const actions = useCatalogActions();
  const [orgId, setOrgId] = useState("");
  return (
    <div className='flex items-center gap-2'>
      <Select value={orgId} onValueChange={setOrgId}>
        <SelectTrigger className='h-8 w-44' aria-label='Org to install into'>
          <SelectValue placeholder='Install into org…' />
        </SelectTrigger>
        <SelectContent>
          {orgs.map((org) => (
            <SelectItem key={org.id} value={org.id}>
              {org.name}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
      <Button
        size='sm'
        variant='outline'
        disabled={!orgId || actions.install.isPending}
        onClick={() =>
          actions.install.mutate(
            { appId: entry.app_id, orgId },
            {
              onSuccess: (row) => toast.success(`Installed in ${row.org_slug}.`),
              onError: failed("install")
            }
          )
        }
      >
        Install
      </Button>
    </div>
  );
}

export function RetireButton({ entry }: { entry: CatalogEntry }) {
  const actions = useCatalogActions();
  const [open, setOpen] = useState(false);
  const count = entry.installs.length;
  return (
    <>
      <Button size='sm' variant='outline' onClick={() => setOpen(true)}>
        Retire
      </Button>
      <AlertDialog open={open} onOpenChange={setOpen}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Retire {entry.name}?</AlertDialogTitle>
            <AlertDialogDescription>
              Turns Default off, removes it from {count} {count === 1 ? "org" : "orgs"} and unlists
              it. Each org's database keeps its records; files the app stored are deleted.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <AlertDialogAction
              onClick={() =>
                actions.retire.mutate(entry.app_id, {
                  onSuccess: () => toast.success(`${entry.name} is retired.`),
                  onError: failed("retire")
                })
              }
            >
              Retire everywhere
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </>
  );
}

/** A default app's orgs without it, and why. */
function NotInstalled({ entry }: { entry: CatalogEntry }) {
  if (entry.not_installed.length === 0) return null;
  return (
    <div className='text-muted-foreground text-xs' data-testid='catalog-not-installed'>
      Not installed:{" "}
      {entry.not_installed
        .map((org) => `${org.org_slug} (${NOT_INSTALLED_REASON[org.reason]})`)
        .join(", ")}
    </div>
  );
}
