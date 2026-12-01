import { Button, ConfirmInline, Field, PlusIcon, ui } from "@oxy-hq/sdk/ui";
import { useState } from "react";
import type { Employee } from "./api";
import { FirstAidKitIcon, PhoneIcon, TrashIcon } from "./icons";
import { Section } from "./Section";

interface NewContact {
  name: string;
  relationship: string;
  phone: string;
}

/** Who to call: HR and the person only (the function sends none to anyone else). */
export function Contacts({
  d,
  busy,
  onAdd,
  onRemove
}: {
  d: Employee;
  busy: string | null;
  onAdd: (c: NewContact) => Promise<boolean>;
  onRemove: (id: string) => Promise<boolean>;
}) {
  const [adding, setAdding] = useState(false);
  const [removing, setRemoving] = useState<string | null>(null);
  if (!d.contacts) return null;
  const editable = d.can.edit_contacts;
  return (
    <Section
      icon={<FirstAidKitIcon />}
      title='Emergency contacts'
      aside={
        editable && !adding ? (
          <Button variant='text' icon={<PlusIcon />} onClick={() => setAdding(true)}>
            Add contact
          </Button>
        ) : undefined
      }
    >
      {d.contacts.length === 0 && !adding && <p className='people-sub'>No one yet. Add who to call if something happens at work.</p>}
      {d.contacts.length > 0 && (
        <ul className='people-list'>
          {d.contacts.map((c) => (
            <li key={c.id} className='people-list__row'>
              <span className='people-list__main'>
                <span>{c.name}</span>
                <span className='people-sub'>{c.relationship || "Contact"}</span>
              </span>
              {c.phone && (
                <a className='people-phone' href={`tel:${c.phone}`}>
                  <PhoneIcon aria-hidden /> {c.phone}
                </a>
              )}
              {editable && (
                <ConfirmInline
                  open={removing === c.id}
                  question={`Remove ${c.name}?`}
                  confirmLabel='Remove'
                  busy={busy === "remove_contact"}
                  busyLabel='Removing…'
                  onConfirm={async () => {
                    if (await onRemove(c.id)) setRemoving(null);
                  }}
                  onCancel={() => setRemoving(null)}
                >
                  <Button variant='text' iconOnly icon={<TrashIcon />} aria-label={`Remove ${c.name}`} onClick={() => setRemoving(c.id)} />
                </ConfirmInline>
              )}
            </li>
          ))}
        </ul>
      )}
      {adding && (
        <form
          className='people-subform'
          onSubmit={async (e) => {
            e.preventDefault();
            const v = Object.fromEntries(new FormData(e.currentTarget).entries()) as unknown as NewContact;
            if (await onAdd(v)) setAdding(false);
          }}
        >
          <div className='people-grid'>
            <Field label='Name' htmlFor='contact-name'>
              <input id='contact-name' name='name' required className={ui.field} />
            </Field>
            <Field label='Relationship' htmlFor='contact-relationship'>
              <input id='contact-relationship' name='relationship' placeholder='Partner, parent…' className={ui.field} />
            </Field>
            <Field label='Phone' htmlFor='contact-phone' className='people-grid__wide'>
              <input id='contact-phone' name='phone' type='tel' required className={ui.field} />
            </Field>
          </div>
          <div className='people-form__actions'>
            <Button variant='text' type='button' onClick={() => setAdding(false)}>
              Cancel
            </Button>
            <Button variant='secondary' type='submit' busy={busy === "add_contact"} busyLabel='Adding…'>
              Add contact
            </Button>
          </div>
        </form>
      )}
    </Section>
  );
}
