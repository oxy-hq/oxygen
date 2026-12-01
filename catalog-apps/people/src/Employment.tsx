import type * as React from "react";
import { Button, Field, ui } from "@oxy-hq/sdk/ui";
import { useState } from "react";
import type { Code, Employee } from "./api";
import { day, today } from "./format";
import { BriefcaseIcon } from "./icons";
import { Section } from "./Section";

const PAY: Code[] = [
  { code: "hourly", label: "Hourly" },
  { code: "salaried", label: "Salaried" }
];
const REHIRE: Code[] = [
  { code: "yes", label: "Eligible" },
  { code: "no", label: "Not eligible" }
];

/** Spans of employment, newest first, and HR's one next step: start, rehire, or end. */
export function Employment({
  d,
  busy,
  onChange
}: {
  d: Employee;
  busy: string | null;
  onChange: (what: "start_employment" | "end_employment", body: Record<string, unknown>) => Promise<boolean>;
}) {
  return (
    <Section
      icon={<BriefcaseIcon />}
      title='Employment'
      aside={d.original_hire && d.employments.length > 1 ? `First hired ${day(d.original_hire)}` : undefined}
    >
      {d.employments.length === 0 ? (
        <p className='people-sub'>No employment recorded.</p>
      ) : (
        <ol className='people-timeline'>
          {d.employments.map((m) => (
            <li key={m.started_on} className='people-timeline__item' data-open={m.ended_on ? undefined : ""}>
              <span className='people-timeline__dates'>
                {day(m.started_on)} – {m.ended_on ? day(m.ended_on) : "now"}
              </span>
              <span>
                {m.type} · {m.pay_basis === "salaried" ? "Salaried" : "Hourly"}
              </span>
              {m.end_reason && (
                <span className='people-sub'>
                  {m.end_reason}
                  {m.rehire_eligible === false ? " · not eligible for rehire" : ""}
                </span>
              )}
            </li>
          ))}
        </ol>
      )}
      {d.can.employment && <NextStep d={d} busy={busy} onChange={onChange} />}
    </Section>
  );
}

function NextStep({
  d,
  busy,
  onChange
}: {
  d: Employee;
  busy: string | null;
  onChange: (what: "start_employment" | "end_employment", body: Record<string, unknown>) => Promise<boolean>;
}) {
  const current = d.employments.find((m) => !m.ended_on);
  // Ending employment is rare and weighty: it waits behind a button, not an open form.
  const [ending, setEnding] = useState(false);
  const read = (e: React.FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    return Object.fromEntries(new FormData(e.currentTarget).entries()) as Record<string, string>;
  };
  if (current && !ending) {
    return (
      <div className='people-form__actions people-form__actions--start'>
        <Button variant='secondary' onClick={() => setEnding(true)}>
          End employment…
        </Button>
      </div>
    );
  }
  if (current) {
    return (
      <form
        className='people-subform'
        onSubmit={async (e) => {
          const v = read(e);
          const done = await onChange("end_employment", {
            ...v,
            rehire_eligible: v.rehire_eligible === "yes"
          });
          if (done) setEnding(false);
        }}
      >
        <p className='people-subform__title'>End employment</p>
        <div className='people-grid people-grid--3'>
          <DateField label='Last day' name='ended_on' />
          <Select label='Reason' name='end_reason_code' options={d.reasons} value='resigned' />
          <Select label='Rehire' name='rehire_eligible' options={REHIRE} value='yes' />
        </div>
        <div className='people-form__actions'>
          <Button variant='text' type='button' onClick={() => setEnding(false)}>
            Cancel
          </Button>
          <Button variant='secondary' type='submit' busy={busy === "end_employment"} busyLabel='Ending…'>
            End employment
          </Button>
        </div>
      </form>
    );
  }
  const again = d.employments.length > 0;
  return (
    <form className='people-subform' onSubmit={(e) => onChange("start_employment", read(e))}>
      <p className='people-subform__title'>{again ? "Rehire" : "Start employment"}</p>
      <div className='people-grid people-grid--3'>
        <DateField label='Start date' name='started_on' />
        <Select label='Type' name='type_code' options={d.types} value='part_time' />
        <Select label='Pay' name='pay_basis' options={PAY} value='hourly' />
      </div>
      <div className='people-form__actions'>
        <Button variant='primary' type='submit' busy={busy === "start_employment"} busyLabel='Saving…'>
          {again ? "Rehire" : "Start employment"}
        </Button>
      </div>
    </form>
  );
}

function DateField({ label, name }: { label: string; name: string }) {
  return (
    <Field label={label} htmlFor={`people-${name}`}>
      <input id={`people-${name}`} name={name} type='date' defaultValue={today()} required className={ui.field} />
    </Field>
  );
}

function Select({ label, name, options, value }: { label: string; name: string; options: Code[]; value: string }) {
  return (
    <Field label={label} htmlFor={`people-${name}`}>
      <select id={`people-${name}`} name={name} defaultValue={value} className={ui.field}>
        {options.map((o) => (
          <option key={o.code} value={o.code}>
            {o.label}
          </option>
        ))}
      </select>
    </Field>
  );
}
