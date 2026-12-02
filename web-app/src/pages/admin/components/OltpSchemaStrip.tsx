import { EyeIcon, EyeSlashIcon } from "@phosphor-icons/react";
import { cn } from "@/libs/shadcn/utils";

/** The shape both surfaces agree on: a schema, and whether analytics reads it. */
export type OltpSchemaChipData = {
  schema: string;
  kind: string;
  analytics_visible: boolean;
};

/**
 * A tenant's schemas, as a strip of chips.
 *
 * **This is the OLTP model rendered directly.** One database holds many
 * mutually-blind schemas with one read-only analyst above them, and the fact an
 * operator actually needs — *can analytics read this app's live rows?* — used
 * to be invisible: the fleet list showed `2`, a count, in a column wide enough
 * for the names. A filled chip means the analyst can read it, an outlined one
 * means it is hidden. Same width, the security-relevant answer instead of a
 * cardinality.
 *
 * Monospace because these are schema-qualified identifiers an operator types
 * into `psql`, not prose.
 *
 * Always read-only. The chips used to become toggle buttons on the org page —
 * a static-looking tag that changed what analysts could read on production with
 * one click and no confirmation. Changing visibility is now an explicit mode
 * (`OltpVisibilityEditor`) that confirms what it will change before it does.
 */
export const OltpSchemaStrip = ({
  schemas,
  className,
  testIdPrefix = "admin-oltp-schema"
}: {
  schemas: OltpSchemaChipData[];
  className?: string;
  testIdPrefix?: string;
}) => {
  if (schemas.length === 0) {
    // `className` here too: the fleet row passes `flex-1` so the status pill after the
    // strip lands at the row's right edge. Dropped on the empty branch, a tenant with no
    // writers drew its pill mid-row while every other row's sat flush right.
    return <span className={cn("text-muted-foreground text-xs", className)}>no writers</span>;
  }
  return (
    <div className={cn("flex flex-wrap items-center gap-1", className)}>
      {schemas.map((s) => (
        <OltpSchemaChip key={s.schema} schema={s} testIdPrefix={testIdPrefix} />
      ))}
    </div>
  );
};

// Fill carries visibility. `bg-primary/10 + text-primary` is the same pair `AppMark` uses
// for its monogram, so a visible schema reads as a first-class object rather than as a
// highlight.
const CHIP_BASE =
  "inline-flex max-w-[14rem] items-center gap-1 rounded border px-1.5 py-0.5 font-mono text-xs leading-none";
const chipTone = (visible: boolean) =>
  visible
    ? "border-primary/25 bg-primary/10 text-primary"
    : "border-border bg-transparent text-muted-foreground";

/** One schema, read-only. Its visibility is said in words too, not only by fill and glyph. */
const OltpSchemaChip = ({
  schema: s,
  testIdPrefix
}: {
  schema: OltpSchemaChipData;
  testIdPrefix: string;
}) => {
  const Glyph = s.analytics_visible ? EyeIcon : EyeSlashIcon;
  return (
    <span
      className={cn(CHIP_BASE, chipTone(s.analytics_visible))}
      title={`${s.schema} · ${s.kind} · analytics ${s.analytics_visible ? "can read it" : "cannot read it"}`}
      data-testid={`${testIdPrefix}-${s.schema}`}
    >
      <Glyph className='size-3 shrink-0' aria-hidden />
      <span className='truncate'>{s.schema}</span>
      <span className='sr-only'>
        {s.analytics_visible ? ", analytics can read it" : ", hidden from analytics"}
      </span>
    </span>
  );
};
