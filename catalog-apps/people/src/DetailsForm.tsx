import type * as React from "react";
import { Button, CheckIcon, Field, ui } from "@oxy-hq/sdk/ui";
import type { Employee, EmployeeRecord, Personal } from "./api";
import { IdentificationCardIcon, LockSimpleIcon, UserCircleIcon } from "./icons";
import { Section } from "./Section";

interface Body {
  record: EmployeeRecord;
  personal?: Personal;
}

/** Work and personal details, one form and one Save: they change together. */
export function DetailsForm({
  d,
  busy,
  saved,
  onSave
}: {
  d: Employee;
  busy: boolean;
  saved: boolean;
  onSave: (body: Body) => void;
}) {
  const r = d.record ?? {};
  const p = d.personal ?? {};
  const locked = !d.can.edit_record;
  const submit = (e: React.FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    const v = Object.fromEntries(new FormData(e.currentTarget).entries()) as Record<string, string>;
    onSave({
      record: {
        employee_number: v.employee_number,
        preferred_name: v.preferred_name,
        pronouns: v.pronouns,
        work_phone: v.work_phone
      },
      personal: d.can.personal
        ? {
            legal_name: v.legal_name,
            birth_date: v.birth_date,
            personal_email: v.personal_email,
            personal_phone: v.personal_phone,
            address: v.address
          }
        : undefined
    });
  };
  return (
    <form onSubmit={submit} className='people-form'>
      <Section icon={<IdentificationCardIcon />} title='Work'>
        <div className='people-grid'>
          <Text label='Employee number' name='employee_number' value={r.employee_number} disabled={!d.can.employee_number} hint={d.can.employee_number ? undefined : "Set by HR"} />
          <Text label='Preferred name' name='preferred_name' value={r.preferred_name} disabled={locked} />
          <Text label='Pronouns' name='pronouns' value={r.pronouns} disabled={locked} />
          <Text label='Work phone' name='work_phone' value={r.work_phone} type='tel' disabled={locked} />
        </div>
      </Section>
      {d.can.personal ? (
        <Section icon={<UserCircleIcon />} title='Personal' aside='Only you and HR see this'>
          <div className='people-grid'>
            <Text label='Legal name' name='legal_name' value={p.legal_name} wide />
            <Text label='Birth date' name='birth_date' value={p.birth_date} type='date' />
            <Text label='Personal phone' name='personal_phone' value={p.personal_phone} type='tel' />
            <Text label='Personal email' name='personal_email' value={p.personal_email} type='email' wide />
            <Text label='Home address' name='address' value={p.address} wide />
          </div>
        </Section>
      ) : (
        <p className='people-locked'>
          <LockSimpleIcon aria-hidden />
          Personal details and emergency contacts are for HR and the person themselves.
        </p>
      )}
      {d.can.edit_record ? (
        <div className='people-form__actions'>
          {saved && (
            <span className='people-saved' role='status'>
              <CheckIcon className={ui.iconInline} /> Saved
            </span>
          )}
          <Button variant='primary' type='submit' busy={busy} busyLabel='Saving…'>
            Save changes
          </Button>
        </div>
      ) : (
        <p className='people-sub people-form__note'>Read-only: HR and the person themselves change this record.</p>
      )}
    </form>
  );
}

function Text({
  label,
  name,
  value,
  type = "text",
  disabled,
  wide,
  hint
}: {
  label: string;
  name: string;
  value: string | null | undefined;
  type?: string;
  disabled?: boolean;
  wide?: boolean;
  hint?: string;
}) {
  const id = `people-${name}`;
  return (
    <Field label={label} htmlFor={id} hint={hint} className={wide ? "people-grid__wide" : undefined}>
      <input id={id} name={name} type={type} defaultValue={value ?? ""} disabled={disabled} className={ui.field} autoComplete='off' />
    </Field>
  );
}
