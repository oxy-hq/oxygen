import { Button, Chip, LoadError, SkeletonRows } from "@oxy-hq/sdk/ui";
import { useState } from "react";
import { type Employee, useChange, useEmployee } from "./api";
import { Avatar } from "./Avatar";
import { Contacts } from "./Contacts";
import { Employment } from "./Employment";
import { jobText, STATUS_LABEL, STATUS_TONE } from "./format";
import { DetailsForm } from "./DetailsForm";

/**
 * One person's record: who they are, then their details, who to call, and their
 * employment. Each section shows only what the caller may see, and offers a change only
 * where the function would take it.
 */
export function PersonRecord({
  userId,
  me,
  onChanged
}: {
  userId: string;
  me: string;
  /** A change landed: the directory re-reads its rows. */
  onChanged: () => void;
}) {
  const employee = useEmployee(userId);
  const change = useChange(userId);
  const [saved, setSaved] = useState<string | null>(null);

  if (employee.loading && !employee.data) return <SkeletonRows rows={5} cols={1} />;
  if (employee.error || !employee.data) {
    return (
      <LoadError title="Couldn't load this record" onRetry={employee.reload}>
        {employee.error?.message}
      </LoadError>
    );
  }
  const d = employee.data;

  /** Runs a change and takes the record it answers with. */
  const apply = async (what: string, body: Record<string, unknown>) => {
    setSaved(null);
    const next = await change.run(what, body);
    if (!next) return false;
    employee.setData(next);
    setSaved(what);
    onChanged();
    return true;
  };

  return (
    <article className='people-record' aria-label={`${d.person.name}'s record`}>
      <Heading d={d} me={me} />
      {change.error && (
        <LoadError noRetry tone='error' title="That didn't save" className='people-record__error'>
          {change.error}
        </LoadError>
      )}
      <DetailsForm d={d} busy={change.busy === "save"} saved={saved === "save"} onSave={(body) => apply("save", { action: "save", ...body })} />
      <Contacts d={d} busy={change.busy} onAdd={(c) => apply("add_contact", { action: "add_contact", ...c })} onRemove={(id) => apply("remove_contact", { action: "remove_contact", contactId: id })} />
      <Employment d={d} busy={change.busy} onChange={(what, body) => apply(what, { action: what, ...body })} />
    </article>
  );
}

function Heading({ d, me }: { d: Employee; me: string }) {
  const name = d.record?.preferred_name || d.person.name;
  return (
    <header className='people-record__head'>
      <Avatar name={name} seed={d.person.id} size='lg' />
      <div className='people-record__who'>
        <h2 className='people-record__name'>
          {name}
          {d.person.id === me && <Chip>You</Chip>}
        </h2>
        <p className='people-sub'>
          {d.person.jobs.length ? d.person.jobs.map(jobText).join(", ") : "No position"}
          {d.record?.pronouns ? ` · ${d.record.pronouns}` : ""}
        </p>
      </div>
      <Chip tone={STATUS_TONE[d.status]}>{STATUS_LABEL[d.status]}</Chip>
    </header>
  );
}
