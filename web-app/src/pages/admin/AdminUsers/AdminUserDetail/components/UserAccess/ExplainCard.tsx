import { CircleNotchIcon } from "@phosphor-icons/react";
import { Button } from "@/components/ui/shadcn/button";
import { Combobox } from "@/components/ui/shadcn/combobox";
import { Input } from "@/components/ui/shadcn/input";
import { Label } from "@/components/ui/shadcn/label";
import { AdminAsync } from "@/pages/admin/components/AdminAsync";
import { AdminSelect } from "@/pages/admin/components/AdminSelect";
import type { ExplainEnvironment, UserAccess } from "@/types/accessControl";
import { ExplainResultView } from "./ExplainResultView";
import { type ExplainForm, useExplainForm } from "./useExplainForm";

const ENVIRONMENTS: { value: ExplainEnvironment; label: string }[] = [
  { value: "production", label: "Production" },
  { value: "staging", label: "Staging" }
];

/** The action, searchable, each shown with its id. `other` actions are listed but disabled. */
const ActionField = ({ form }: { form: ExplainForm }) => {
  const actions = form.catalog.data?.actions ?? [];
  return (
    <div className='min-w-64 flex-1' data-testid='admin-explain-action'>
      <Label className='text-xs'>Action</Label>
      <div className='mt-1'>
        <Combobox
          className='w-full'
          placeholder='Pick an action'
          searchPlaceholder='Search actions'
          value={form.action}
          onValueChange={form.setAction}
          items={actions.map((a) => ({
            value: a.id,
            label: a.target === "other" ? `${a.id} · not explainable here` : a.id,
            searchText: a.id
          }))}
        />
      </div>
      {form.target === "other" ? (
        <p className='mt-1 text-muted-foreground text-xs' title='Not explainable here'>
          Not explainable here
        </p>
      ) : null}
    </div>
  );
};

/** The target: the person's own orgs, workspaces or apps to pick from, and any id to paste. */
const TargetField = ({ form }: { form: ExplainForm }) => {
  if (!form.kind || form.kind === "platform") return null;
  const known = form.options.some((o) => o.value === form.targetId);
  const noun = { org: "Organization", workspace: "Workspace", app: "App" }[form.kind];
  return (
    <div
      className='flex min-w-64 flex-1 flex-wrap items-end gap-2'
      data-testid='admin-explain-target'
    >
      <div>
        <Label className='text-xs'>{noun}</Label>
        <div className='mt-1'>
          <AdminSelect
            value={known ? form.targetId : ""}
            onChange={form.setTargetId}
            label={noun}
            testId='admin-explain-target-select'
            className='w-56'
            options={[{ value: "", label: "Pick…" }, ...form.options]}
          />
        </div>
      </div>
      <Input
        value={form.targetId}
        onChange={(e) => form.setTargetId(e.target.value)}
        placeholder='or paste an id'
        aria-label={`${noun} id`}
        className='h-7 w-64 font-mono text-xs'
        data-testid='admin-explain-target-id'
      />
    </div>
  );
};

/** Production unless asked: an app action can answer differently on staging. */
const EnvironmentField = ({ form }: { form: ExplainForm }) =>
  form.kind === "app" ? (
    <div>
      <Label className='text-xs'>Environment</Label>
      <div className='mt-1'>
        <AdminSelect
          value={form.environment}
          onChange={(v) => form.setEnvironment(v as ExplainEnvironment)}
          label='Environment'
          testId='admin-explain-environment'
          className='w-32'
          options={ENVIRONMENTS}
        />
      </div>
    </div>
  ) : null;

/**
 * "Can this person…": ask the authority model about one action, and see the whole
 * answer. A read: nothing here changes access.
 */
export const ExplainCard = ({
  userId,
  access
}: {
  userId: string;
  access: UserAccess | undefined;
}) => {
  const form = useExplainForm(userId, access);
  return (
    <section
      className='space-y-3 border border-border/60 bg-card p-4'
      data-testid='admin-user-explain'
    >
      <h3 className='font-semibold text-md'>Can this person…</h3>
      <AdminAsync query={form.catalog} noun='the action list' rows={1}>
        {() => (
          <div className='flex flex-wrap items-end gap-3'>
            <ActionField form={form} />
            <TargetField form={form} />
            <EnvironmentField form={form} />
            <span title={form.blocker ?? undefined}>
              <Button
                size='sm'
                onClick={form.submit}
                disabled={!!form.blocker || form.explain.isPending}
                data-testid='admin-explain-submit'
              >
                {form.explain.isPending && <CircleNotchIcon className='size-3 animate-spin' />}
                Explain
              </Button>
            </span>
          </div>
        )}
      </AdminAsync>
      {form.explain.isError && (
        <AdminAsync
          query={{
            isError: true,
            data: undefined,
            error: form.explain.error,
            refetch: form.submit
          }}
          noun='the answer'
        >
          {() => null}
        </AdminAsync>
      )}
      {form.explain.data && <ExplainResultView result={form.explain.data} />}
    </section>
  );
};
