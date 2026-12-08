import { DotsThreeIcon } from "@phosphor-icons/react";
import { useMemo, useState } from "react";
import { Link } from "react-router-dom";
import { toast } from "sonner";
import { AppMark } from "@/components/apps/AppMark";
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
import { Combobox } from "@/components/ui/shadcn/combobox";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger
} from "@/components/ui/shadcn/dropdown-menu";
import { useCatalogActions } from "@/hooks/api/catalog/useCatalog";
import { useAdminOrgOptions } from "@/hooks/api/featureFlags";
import type { CatalogEntry } from "@/services/api/catalog";
import { countOf } from "../../utils";
import { catalogHref } from "../catalogBrowserModel";
import { InstallTable, NotInstalledList } from "./InstallTable";

const failed = (what: string) => (err: unknown) =>
  toast.error(err instanceof Error ? err.message : `Could not ${what}.`);

/**
 * One built-in app, laid out in the order an operator works it: who it is, whether Oxy
 * installs it everywhere, where it is installed (problems first), and where it is not.
 *
 * Retire lives behind the `…` menu, not beside Install: it removes the app from every
 * org at once, and a destructive verb one pixel from the everyday one was the easiest
 * mistake on the old page to make.
 */
export function CatalogAppCard({ entry, query = "" }: { entry: CatalogEntry; query?: string }) {
  const installs = entry.installs_total ?? entry.installs.length;
  return (
    <section
      className='flex min-w-0 flex-col border bg-card'
      data-testid={`catalog-app-${entry.slug}`}
    >
      <header className='flex flex-wrap items-center gap-3 px-4 py-3'>
        <AppMark name={entry.name} size='lg' />
        <div className='min-w-0 flex-1'>
          <Link
            to={catalogHref(entry.app_id, null, query)}
            className='truncate font-semibold text-md hover:underline'
            data-testid={`catalog-app-${entry.slug}-open`}
          >
            {entry.name}
          </Link>
          <div className='truncate text-muted-foreground text-xs'>
            from {entry.publisher_org_slug} · in {countOf(installs, "org")}
          </div>
        </div>
        <InstallIntoOrg entry={entry} />
        <MoreActions entry={entry} />
      </header>

      <DefaultSetting entry={entry} />

      <div className='border-t'>
        <InstallTable entry={entry} query={query} />
        <NotInstalledList entry={entry} query={query} />
      </div>
    </section>
  );
}

/**
 * Default, said as what it does: Oxy puts the app into every org on its own. A state
 * with an explicit Change, never a live switch — turning it on installs into every org
 * on the next sweep, so the confirm names that before it happens.
 */
function DefaultSetting({ entry }: { entry: CatalogEntry }) {
  const actions = useCatalogActions();
  const [confirm, setConfirm] = useState(false);
  const on = entry.is_default;
  return (
    <div
      className='flex items-center gap-3 border-t px-4 py-2.5 text-xs'
      data-testid={`catalog-default-${entry.slug}`}
    >
      <span className='min-w-0 flex-1'>
        <span className='font-medium'>Install in every org: {on ? "on" : "off"}</span>
        <span className='text-muted-foreground'>
          {on ? " · new orgs get it on the next sweep" : " · only orgs you add it to"}
        </span>
      </span>
      <Button
        size='sm'
        variant='outline'
        disabled={actions.setDefault.isPending}
        onClick={() => setConfirm(true)}
        data-testid={`catalog-default-${entry.slug}-change`}
      >
        {on ? "Turn off…" : "Turn on…"}
      </Button>
      <AlertDialog open={confirm} onOpenChange={setConfirm}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>
              {on
                ? `Stop installing ${entry.name} everywhere?`
                : `Install ${entry.name} in every org?`}
            </AlertDialogTitle>
            <AlertDialogDescription>
              {on
                ? "Orgs that have it keep it. New orgs will not get it unless you add it."
                : "The next sweep installs it into every org that does not have it yet."}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <AlertDialogAction
              data-testid={`catalog-default-${entry.slug}-confirm`}
              onClick={() =>
                actions.setDefault.mutate(
                  { appId: entry.app_id, on: !on },
                  { onError: failed("change the default") }
                )
              }
            >
              {on ? "Turn off" : "Turn on"}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </div>
  );
}

/** Pick an org (searchable, orgs that already have it left out), then Install. */
export function InstallIntoOrg({ entry }: { entry: CatalogEntry }) {
  const { orgs } = useAdminOrgOptions();
  const actions = useCatalogActions();
  const [orgId, setOrgId] = useState("");
  const items = useMemo(() => {
    const has = new Set(entry.installs.map((i) => i.org_id));
    return orgs.filter((o) => !has.has(o.id)).map((o) => ({ value: o.id, label: o.name }));
  }, [orgs, entry.installs]);
  return (
    <div className='flex items-center gap-2' data-testid={`catalog-install-into-${entry.slug}`}>
      <Combobox
        items={items}
        value={orgId}
        onValueChange={setOrgId}
        placeholder='Add to an org…'
        searchPlaceholder='Find an org'
        className='h-8 w-48 text-xs'
      />
      <Button
        size='sm'
        disabled={!orgId || actions.install.isPending}
        data-testid={`catalog-install-into-${entry.slug}-submit`}
        onClick={() =>
          actions.install.mutate(
            { appId: entry.app_id, orgId },
            {
              onSuccess: (row) => {
                toast.success(`Installed in ${row.org_slug}.`);
                setOrgId("");
              },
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

/** The rare, destructive verbs, one menu away. */
function MoreActions({ entry }: { entry: CatalogEntry }) {
  const actions = useCatalogActions();
  const [confirm, setConfirm] = useState(false);
  const count = entry.installs_total ?? entry.installs.length;
  return (
    <>
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <Button
            size='sm'
            variant='ghost'
            aria-label={`More actions for ${entry.name}`}
            data-testid={`catalog-app-${entry.slug}-more`}
          >
            <DotsThreeIcon className='size-4' aria-hidden />
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align='end'>
          <DropdownMenuItem
            className='text-destructive'
            onSelect={() => setConfirm(true)}
            data-testid={`catalog-app-${entry.slug}-retire`}
          >
            Retire…
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
      <AlertDialog open={confirm} onOpenChange={setConfirm}>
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
