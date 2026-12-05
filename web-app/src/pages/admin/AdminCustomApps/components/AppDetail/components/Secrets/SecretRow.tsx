import { KeyIcon, WarningIcon } from "@phosphor-icons/react";
import { cn } from "@/libs/shadcn/utils";
import type { AppSecretEntry } from "@/types/apps";
import { CopyFrom } from "./CopyFrom";
import { SecretActions, SecretBadges } from "./SecretRowParts";
import { inheritsFrom } from "./secretState";

/**
 * One key. Four states, and only one of them is loud:
 *
 * - **Missing** — the build asks for it and nothing a run would read is stored.
 *   Carries the row's only colour and its only filled button, because it is the
 *   only row that is a task rather than a fact.
 * - **Inherited** — nothing is stored here but a run reads another value:
 *   outside production, staging's in a sandbox or production's for a `shared`
 *   key; in production, a workspace secret shared with the app. Says whose,
 *   quietly: it works, and setting a value here would override it.
 * - **Set** — no badge. A tick beside every healthy key would compete with the
 *   one row that needs reading.
 * - **Undeclared** — stored, but nothing in the active build asks for it. A
 *   quiet outline badge, not a warning: a token a function refreshed into place
 *   via `ctx.secrets.set` lives here permanently and is working exactly as
 *   intended.
 */
export const SecretRow = ({
  appId,
  environment,
  entry,
  productionHolds,
  onSet
}: {
  appId: string;
  /** The environment this row's key lives in; reveal and delete act there. */
  environment: string;
  entry: AppSecretEntry;
  /** Production stores this key (from production's own view); `undefined`
   *  while that is unknown. */
  productionHolds?: boolean;
  /** Opens the set/rotate dialog for this key. */
  onSet: (key: string) => void;
}) => {
  const inheritedFrom = inheritsFrom(entry, productionHolds);
  const missing = !entry.is_set && !inheritedFrom;
  const urgent = missing && entry.required;

  return (
    <li
      className={cn(
        " border bg-card px-3 py-2",
        urgent ? "border-destructive/40" : "border-border"
      )}
      data-testid={`admin-app-secret-${entry.key}`}
    >
      <div className='flex items-center gap-2'>
        {urgent ? (
          <WarningIcon className='size-3.5 shrink-0 text-destructive' />
        ) : (
          <KeyIcon
            className={cn(
              "size-3.5 shrink-0",
              entry.is_set ? "text-vis-violet" : "text-muted-foreground"
            )}
          />
        )}
        <span
          className={cn(
            "truncate font-mono text-xs",
            !entry.is_set && !urgent && "text-muted-foreground"
          )}
        >
          {entry.key}
        </span>

        <SecretBadges
          entry={entry}
          inheritedFrom={inheritedFrom}
          missing={missing}
          urgent={urgent}
        />

        <SecretActions
          appId={appId}
          environment={environment}
          entry={entry}
          urgent={urgent}
          onSet={onSet}
        />
      </div>

      {entry.description && (
        <p className='mt-1 pl-5 text-muted-foreground text-xs'>{entry.description}</p>
      )}
      <CopyFrom
        appId={appId}
        environment={environment}
        entry={entry}
        productionHolds={productionHolds}
      />
    </li>
  );
};
