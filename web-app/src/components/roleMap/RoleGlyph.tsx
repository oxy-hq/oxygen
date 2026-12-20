import { cn } from "@/libs/shadcn/utils";
import type { RoleCell } from "./roleMapModel";

/**
 * One cell's mark. Shape carries the role (a solid square is an admin, an open one a
 * member, a dot nobody), and weight carries where it comes from: dark for a grant,
 * light for what the org role or an org-wide app already gives. No colour: on this
 * surface colour means something is wrong, and a role is not.
 */
export const RoleGlyph = ({
  held,
  granted,
  className
}: {
  /** The role the mark stands for; null draws the "nobody" dot. */
  held: RoleCell["role"];
  granted: boolean;
  className?: string;
}) => {
  if (!held) return <span aria-hidden className={cn("size-1 rounded-full bg-border", className)} />;
  const admin = held === "admin";
  return (
    <span
      aria-hidden
      data-role={held}
      data-granted={granted || undefined}
      className={cn(
        "size-3 shrink-0",
        admin && (granted ? "bg-foreground" : "bg-muted-foreground/50"),
        !admin && "border-2",
        !admin && (granted ? "border-foreground" : "border-muted-foreground/50"),
        className
      )}
    />
  );
};

const LEGEND: { label: string; held: RoleCell["role"]; granted: boolean }[] = [
  { label: "Admin", held: "admin", granted: true },
  { label: "Member", held: "member", granted: true },
  { label: "No access", held: null, granted: false }
];

/** What the marks mean, beside the table that uses them. */
export const RoleLegend = ({ "data-testid": testId }: { "data-testid"?: string }) => (
  <div
    className='flex flex-wrap items-center gap-x-4 gap-y-1 text-muted-foreground text-xs'
    data-testid={testId}
  >
    {LEGEND.map((entry) => (
      <span key={entry.label} className='inline-flex items-center gap-1.5'>
        <span className='inline-flex size-3 items-center justify-center'>
          <RoleGlyph held={entry.held} granted={entry.granted} />
        </span>
        {entry.label}
      </span>
    ))}
    <span className='inline-flex items-center gap-1.5'>
      <RoleGlyph held='admin' granted={false} />
      <RoleGlyph held='member' granted={false} />
      Lighter: from the org role or an org-wide app
    </span>
  </div>
);
