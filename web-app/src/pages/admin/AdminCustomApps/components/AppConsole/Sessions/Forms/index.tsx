import { TextboxIcon, WarningIcon } from "@phosphor-icons/react";
import { useState } from "react";
import { useAppForms, useFormFields } from "@/hooks/api/customApps/useAppForms";
import { isReplayStoreMissing } from "@/hooks/api/customApps/useAppReplays";
import { cn } from "@/libs/shadcn/utils";
import { AdminAsync } from "@/pages/admin/components/AdminAsync";
import { AdminEmptyState } from "@/pages/admin/components/AdminEmptyState";
import type { FormSummary } from "@/services/api/appForms";
import type { CustomApp } from "@/types/apps";
import { environmentLabel } from "../../../AppDetail/components/Secrets/environmentLabel";
import { ConsolePanel } from "../../../ConsolePanel";
import type { Scope } from "../../pages/layout";
import { SegmentToggle } from "../SegmentToggle";
import { ReplayStoreMissing } from "../SessionsEmpty";
import { type ReplayWindow, WINDOWS, windowOf } from "../windows";
import { FieldsTable } from "./FieldsTable";
import { biggestLeak, completion, formKey, formName } from "./formsView";

/**
 * How people use the app's forms, from their recorded sessions: which forms they
 * start and finish, and for one form, which fields take long, get left empty, get
 * come back to, and where people give up. The recorder sends a field's name, the
 * time spent and whether it held something when left; never what was typed.
 */
export const FormsTab = ({
  app,
  environment,
  scope
}: {
  app: CustomApp;
  environment: string;
  scope: Scope;
}) => {
  const [range, setRange] = useState<ReplayWindow>(WINDOWS[1]);
  const [picked, setPicked] = useState<string | null>(null);
  const query = { hours: range.value, environment };
  const forms = useAppForms(app.org_slug, app.slug, query);
  const current = forms.data?.find((f) => formKey(f) === picked) ?? forms.data?.[0] ?? null;
  return (
    <div className='flex flex-col gap-3' data-testid='admin-app-forms'>
      <ConsolePanel
        id='forms'
        title='Forms'
        scope={scope}
        info='Forms people used in recorded sessions: how many started one (focused a field) and how many submitted it. Field values are never recorded.'
        actions={
          <SegmentToggle
            value={range.value}
            options={WINDOWS}
            onChange={(hours) => setRange(windowOf(hours))}
            label='Window'
            testId='admin-app-forms-window'
          />
        }
      >
        {isReplayStoreMissing(forms.error) ? (
          <div className='-m-3'>
            <ReplayStoreMissing />
          </div>
        ) : (
          <AdminAsync
            query={forms}
            noun='the forms people used'
            rows={2}
            isEmpty={(list) => list.length === 0}
            empty={<NoForms where={environmentLabel(environment)} range={range} />}
          >
            {(list) => (
              <FormList
                forms={list}
                picked={current ? formKey(current) : null}
                onPick={setPicked}
              />
            )}
          </AdminAsync>
        )}
      </ConsolePanel>
      {current ? (
        <FormFieldsPanel app={app} environment={environment} range={range} form={current} />
      ) : null}
    </div>
  );
};

const NoForms = ({ where, range }: { where: string; range: ReplayWindow }) => (
  <AdminEmptyState
    size='inline'
    icon={TextboxIcon}
    title={`No form was used in ${where.toLowerCase()} in the last ${range.phrase}.`}
    description='Forms are read from recorded sessions, so only an app that records sessions has them.'
    data-testid='admin-app-forms-empty'
  />
);

/** Every form, busiest first, each with a bar of how many who started it finished. */
const FormList = ({
  forms,
  picked,
  onPick
}: {
  forms: FormSummary[];
  picked: string | null;
  onPick: (key: string) => void;
}) => (
  <ul className='-m-3' data-testid='admin-app-forms-list'>
    {forms.map((f) => {
      const done = completion(f);
      const key = formKey(f);
      return (
        <li key={key} className='border-border/60 border-b last:border-b-0'>
          <button
            type='button'
            aria-pressed={key === picked}
            onClick={() => onPick(key)}
            className={cn(
              "grid w-full grid-cols-[minmax(0,1fr)_auto] items-center gap-x-4 px-3 py-2 text-left text-xs transition-colors",
              key === picked ? "bg-row-selected" : "hover:bg-muted/40"
            )}
            data-testid={`admin-app-form-${f.form || "none"}`}
          >
            <span className='min-w-0'>
              <span className='block truncate font-medium'>{formName(f)}</span>
              <span className='block truncate font-mono text-muted-foreground'>{f.path}</span>
            </span>
            <span className='w-40 text-right tabular-nums'>
              <span className='font-medium'>{done}%</span>
              <span className='text-muted-foreground'>
                {" "}
                finished · {f.submitted}/{f.started}
              </span>
              <span className='mt-1 block h-1 w-full bg-muted' aria-hidden>
                <span
                  className='block h-1 bg-status-success-series'
                  style={{ width: `${done}%` }}
                />
              </span>
            </span>
          </button>
        </li>
      );
    })}
  </ul>
);

/** The picked form's fields, and the one people leave from most, said first. */
const FormFieldsPanel = ({
  app,
  environment,
  range,
  form
}: {
  app: CustomApp;
  environment: string;
  range: ReplayWindow;
  form: FormSummary;
}) => {
  const fields = useFormFields(app.org_slug, app.slug, {
    hours: range.value,
    environment,
    path: form.path,
    form: form.form
  });
  const leak = fields.data ? biggestLeak(fields.data) : null;
  return (
    <ConsolePanel
      id='form-fields'
      title={formName(form)}
      info='Each field in the order people reach it. Reached: share of the sessions that started the form. Time: median per session. Left blank: left empty the last time. Came back: focused again after leaving it. Gave up here: never submitted, and this was the last field touched.'
    >
      <AdminAsync query={fields} noun="this form's fields" rows={3}>
        {(list) => (
          <div className='flex flex-col gap-3'>
            {leak ? (
              <p
                className='-mx-3 -mt-3 flex items-center gap-1.5 border-border/60 border-b bg-status-warning-bg px-3 py-2 text-xs'
                data-testid='admin-app-form-leak'
              >
                <WarningIcon className='size-3.5 shrink-0 text-status-warning' aria-hidden />
                Most people who gave up left from{" "}
                <span className='font-medium font-mono'>{leak.field}</span>
                <span className='text-muted-foreground'>
                  ({leak.dropOffs} {leak.dropOffs === 1 ? "session" : "sessions"})
                </span>
              </p>
            ) : null}
            <FieldsTable fields={list} />
          </div>
        )}
      </AdminAsync>
    </ConsolePanel>
  );
};
