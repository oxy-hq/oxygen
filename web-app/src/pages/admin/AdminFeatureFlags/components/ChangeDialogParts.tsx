import { useId } from "react";
import { Button } from "@/components/ui/shadcn/button";
import { Label } from "@/components/ui/shadcn/label";
import { Switch } from "@/components/ui/shadcn/switch";
import type { FeatureFlag } from "@/services/api/featureFlags";
import { FallthroughEditor } from "../FallthroughEditor";
import { OverrideList } from "../OverrideList";
import type { OrgOption } from "../rules";
import type { FlagChange } from "../useFlagChange";

function Section({ title, children }: { title: string; children: React.ReactNode }) {
  return (
    <section className='space-y-2.5'>
      <h3 className='font-semibold text-md'>{title}</h3>
      {children}
    </section>
  );
}

function serveLine(flag: FeatureFlag, enabled: boolean): string {
  if (!enabled) return `Off: every org gets ${flag.variants[0] ?? "off"}, whatever the rules say.`;
  return flag.per_org ? "On: orgs get what the rules below say." : "On for every org.";
}

/** "Serve <flag>": the switch, labelled for what checked means, and what it does now. */
export const ServeSwitch = ({ flag, change }: { flag: FeatureFlag; change: FlagChange }) => {
  const id = useId();
  return (
    <section className='flex items-start justify-between gap-4'>
      <div className='space-y-1'>
        <Label htmlFor={id} className='font-semibold text-md'>
          Serve <span className='font-mono'>{flag.key}</span>
        </Label>
        <p className='text-muted-foreground text-xs'>{serveLine(flag, change.enabled)}</p>
      </div>
      <Switch
        id={id}
        checked={change.enabled}
        onCheckedChange={change.setEnabled}
        disabled={change.pending}
        data-testid='feature-flag-serve-switch'
      />
    </section>
  );
};

/** Everyone else, Orgs and Users, or the note that Save will clear them. */
export const RulesEditor = ({
  flag,
  change,
  orgs
}: {
  flag: FeatureFlag;
  change: FlagChange;
  orgs: OrgOption[];
}) => {
  const { draft, setDraft } = change;
  if (change.cleared) {
    return (
      <p className='text-xs' data-testid='feature-flag-rules-cleared'>
        Rules will be cleared: a plain global flag again.{" "}
        <button
          type='button'
          className='underline underline-offset-2'
          onClick={() => change.setCleared(false)}
        >
          Undo
        </button>
      </p>
    );
  }
  return (
    <>
      <Section title='Everyone else'>
        <FallthroughEditor variants={flag.variants} draft={draft} onChange={setDraft} />
      </Section>
      <Section title='Orgs'>
        <OverrideList
          kind='org'
          entries={draft.orgs}
          variants={flag.variants}
          orgs={orgs}
          onChange={(next) => setDraft({ ...draft, orgs: next })}
        />
      </Section>
      <Section title='Users'>
        <OverrideList
          kind='user'
          entries={draft.users}
          variants={flag.variants}
          orgs={orgs}
          onChange={(next) => setDraft({ ...draft, users: next })}
        />
      </Section>
    </>
  );
};

/** Clear rules (per-org flags only), Cancel and Save. */
export const ChangeFooterButtons = ({
  flag,
  change,
  onClose
}: {
  flag: FeatureFlag;
  change: FlagChange;
  onClose: () => void;
}) => {
  const nothingToClear = !flag.targeting && !flag.targeting_error;
  return (
    <>
      {flag.per_org ? (
        <Button
          type='button'
          variant='ghost'
          size='sm'
          className='text-destructive text-xs hover:text-destructive'
          disabled={change.pending || change.cleared || nothingToClear}
          onClick={() => change.setCleared(true)}
          data-testid='feature-flag-rules-clear'
        >
          Clear rules
        </Button>
      ) : (
        <span />
      )}
      <div className='flex gap-2'>
        <Button
          type='button'
          variant='outline'
          size='sm'
          className='text-xs'
          disabled={change.pending}
          onClick={onClose}
          data-testid='feature-flag-rules-cancel'
        >
          Cancel
        </Button>
        <Button
          type='button'
          size='sm'
          className='text-xs'
          disabled={!change.canSave}
          onClick={change.save}
          data-testid='feature-flag-rules-save'
        >
          {change.pending ? "Saving…" : "Save"}
        </Button>
      </div>
    </>
  );
};
