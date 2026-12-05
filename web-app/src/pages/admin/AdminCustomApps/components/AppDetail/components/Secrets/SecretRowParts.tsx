import { EyeIcon, EyeSlashIcon, TrashIcon } from "@phosphor-icons/react";
import { useEffect, useRef, useState } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/shadcn/button";
import { useDeleteAppSecret } from "@/hooks/api/customApps/useAppSecrets";
import { cn } from "@/libs/shadcn/utils";
import { relativeTime } from "@/pages/admin/utils";
import { CustomAppsService } from "@/services/api/customApps";
import type { AppSecretEntry } from "@/types/apps";
import type { inheritsFrom } from "./secretState";

export const StateBadge = ({
  tone,
  title,
  testId,
  children
}: {
  tone: "destructive" | "muted" | "outline";
  title?: string;
  testId?: string;
  children: React.ReactNode;
}) => (
  <span
    title={title}
    data-testid={testId}
    className={cn(
      "shrink-0 px-1.5 py-px font-medium text-xs",
      tone === "destructive" && "bg-destructive/15 text-destructive",
      tone === "muted" && "bg-muted text-muted-foreground",
      tone === "outline" && "border border-border text-muted-foreground"
    )}
  >
    {children}
  </span>
);

/**
 * Fetches the value on demand and holds it in local state only.
 *
 * Deliberately not a react-query call: a decrypted secret in the query cache
 * outlives the row, survives navigation, and lands in any devtools pane looking
 * at the cache. Here it exists while the eye is open and is dropped when it
 * closes.
 */
const RevealButton = ({
  appId,
  environment,
  secretKey
}: {
  appId: string;
  environment: string;
  secretKey: string;
}) => {
  const [value, setValue] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const toggle = async () => {
    if (value !== null) {
      setValue(null);
      return;
    }
    setBusy(true);
    try {
      setValue(await CustomAppsService.revealSecret(appId, secretKey, environment));
    } catch {
      toast.error(`Couldn't read ${secretKey}.`);
    } finally {
      setBusy(false);
    }
  };

  return (
    <>
      <Button
        type='button'
        size='sm'
        variant='ghost'
        className='h-6 w-6 p-0'
        disabled={busy}
        onClick={toggle}
        title={value === null ? "Reveal value" : "Hide value"}
        aria-label={value === null ? `Reveal ${secretKey}` : `Hide ${secretKey}`}
      >
        {value === null ? <EyeIcon className='size-3' /> : <EyeSlashIcon className='size-3' />}
      </Button>
      {value !== null && (
        <code
          className='max-w-40 truncate bg-muted px-1.5 py-px text-xs'
          title={value}
          data-testid={`admin-app-secret-value-${secretKey}`}
        >
          {value}
        </code>
      )}
    </>
  );
};

/** Two clicks, no dialog: the second click within the confirm window deletes.
 *  A modal for one destructive row in a dense operator list is more ceremony
 *  than the action deserves, but one click alone is too few. */
const DeleteButton = ({
  appId,
  environment,
  secretKey
}: {
  appId: string;
  environment: string;
  secretKey: string;
}) => {
  const [armed, setArmed] = useState(false);
  const disarm = useRef<ReturnType<typeof setTimeout>>(undefined);
  const del = useDeleteAppSecret(appId, environment);

  // Collapsing the Secrets section unmounts an armed row mid-countdown, so the
  // timer has to be cancelled — otherwise it fires `setArmed` on a component
  // that is gone. Also cleared on re-arm, so two clicks don't leave two timers
  // racing to disarm the row.
  useEffect(() => () => clearTimeout(disarm.current), []);

  const click = () => {
    if (!armed) {
      setArmed(true);
      clearTimeout(disarm.current);
      disarm.current = setTimeout(() => setArmed(false), 3000);
      return;
    }
    del.mutate(secretKey, {
      onSuccess: () => toast.success(`Deleted ${secretKey}.`),
      onError: () => toast.error(`Couldn't delete ${secretKey}.`)
    });
  };

  return (
    <Button
      type='button'
      size='sm'
      variant='ghost'
      className={cn("h-6 px-2 text-xs", armed && "text-destructive")}
      disabled={del.isPending}
      onClick={click}
      title={armed ? "Click again to delete" : `Delete ${secretKey}`}
    >
      {armed ? "Confirm" : <TrashIcon className='size-3' />}
    </Button>
  );
};

/** The row's state badges: whichever of Missing, Not set, inherited, Shared, Undeclared apply. */
export const SecretBadges = ({
  entry,
  inheritedFrom,
  missing,
  urgent
}: {
  entry: AppSecretEntry;
  inheritedFrom: ReturnType<typeof inheritsFrom>;
  missing: boolean;
  urgent: boolean;
}) => (
  <>
    {urgent && <StateBadge tone='destructive'>Missing</StateBadge>}
    {missing && !urgent && <StateBadge tone='muted'>Not set</StateBadge>}
    {inheritedFrom && (
      <StateBadge tone='muted' testId={`admin-app-secret-inherits-${entry.key}`}>
        {inheritedFrom === "workspace"
          ? "Shared from the workspace"
          : `Uses ${inheritedFrom}’s value`}
      </StateBadge>
    )}
    {entry.shared && (
      <StateBadge
        tone='outline'
        title="Declared shared: with no value of its own, a non-production environment reads production's."
      >
        Shared
      </StateBadge>
    )}
    {entry.is_set && !entry.declared && <StateBadge tone='outline'>Undeclared</StateBadge>}
  </>
);

/** When the value last changed, then Reveal, Set / Rotate and Delete. */
export const SecretActions = ({
  appId,
  environment,
  entry,
  urgent,
  onSet
}: {
  appId: string;
  environment: string;
  entry: AppSecretEntry;
  urgent: boolean;
  onSet: (key: string) => void;
}) => (
  <div className='ml-auto flex shrink-0 items-center gap-1'>
    {entry.is_set && (
      <span className='mr-1 text-xs text-muted-foreground'>
        {relativeTime(entry.updated_at)}
        {entry.updated_by_email ? ` · ${entry.updated_by_email}` : ""}
      </span>
    )}
    {entry.is_set && <RevealButton appId={appId} environment={environment} secretKey={entry.key} />}
    <Button
      type='button'
      size='sm'
      variant={urgent ? "default" : "ghost"}
      className='h-6 px-2 text-xs'
      onClick={() => onSet(entry.key)}
    >
      {entry.is_set ? "Rotate" : "Set"}
    </Button>
    {entry.is_set && <DeleteButton appId={appId} environment={environment} secretKey={entry.key} />}
  </div>
);
