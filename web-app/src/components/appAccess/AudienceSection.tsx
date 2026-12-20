import { eyebrow, note } from "@/components/ui/reference/tokens";
import { cn } from "@/libs/shadcn/utils";
import type { AppAudience, AudiencePerson } from "@/types/accessControl";
import { countText, howText, identityText, roleText } from "./audience";

const PersonRow = ({ person }: { person: AudiencePerson }) => (
  <li
    className='grid grid-cols-[minmax(0,1.4fr)_minmax(0,1.6fr)_4.5rem_minmax(0,1.6fr)] items-baseline gap-3 py-1.5 text-md'
    data-testid={`app-access-audience-person-${person.user_id}`}
  >
    <span className='truncate font-medium'>{person.name}</span>
    <span className='truncate text-muted-foreground'>{identityText(person)}</span>
    <span>{roleText(person.app_role)}</span>
    <span className='truncate text-muted-foreground'>{howText(person)}</span>
  </li>
);

/** The state the list is in: loading, failed (never read as empty), or the people. */
const Body = ({
  status,
  audience
}: {
  status: "pending" | "error" | "success";
  audience: AppAudience | undefined;
}) => {
  if (status === "pending") {
    return (
      <p className={note} data-testid='app-access-audience-loading'>
        Loading…
      </p>
    );
  }
  if (status === "error" || !audience) {
    return (
      <p className={note} role='alert' data-testid='app-access-audience-error'>
        Couldn't load who can open this.
      </p>
    );
  }
  const people = audience.people ?? [];
  return (
    <ul
      className='max-h-64 divide-y divide-border-subtle overflow-y-auto'
      data-testid='app-access-audience-list'
    >
      {people.map((p) => (
        <PersonRow key={`${p.kind}:${p.user_id}`} person={p} />
      ))}
    </ul>
  );
};

/**
 * Who can open this app, as saved: the people the server's own check lets in, and how
 * each of them gets in. Under the grants, so an edit above is read against it; while the
 * form has unsaved edits the list says it is the saved access, not a preview.
 */
export function AudienceSection({
  status,
  audience,
  dirty
}: {
  status: "pending" | "error" | "success";
  audience: AppAudience | undefined;
  dirty: boolean;
}) {
  return (
    <section className='flex flex-col gap-2' data-testid='app-access-audience'>
      <div className='flex items-baseline justify-between gap-3'>
        <h3 className={eyebrow}>Who can open this</h3>
        {status === "success" && audience ? (
          <p className={cn(note, "tabular-nums")} data-testid='app-access-audience-count'>
            {countText(audience)}
          </p>
        ) : null}
      </div>
      {dirty && status === "success" ? (
        <p className={note} data-testid='app-access-audience-saved'>
          Saved access:
        </p>
      ) : null}
      <Body status={status} audience={audience} />
      <p className={note} data-testid='app-access-audience-staff'>
        Oxy staff who support this org can also open it.
      </p>
    </section>
  );
}
