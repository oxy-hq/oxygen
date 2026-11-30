import { BuildingsIcon, CheckIcon, LockSimpleIcon } from "@phosphor-icons/react";
import { eyebrow, iconControl, note, textMd, tile } from "@/components/ui/reference/tokens";
import { cn } from "@/libs/shadcn/utils";
import type { AppVisibility } from "@/types/appAccess";

const OPTIONS: {
  value: AppVisibility;
  label: string;
  detail: string;
  icon: typeof BuildingsIcon;
}[] = [
  {
    value: "org",
    label: "Everyone in the organization",
    detail: "Anyone who can sign in to this organization sees the app on their home page.",
    icon: BuildingsIcon
  },
  {
    value: "members",
    label: "Only people you choose",
    detail: "The app is hidden from everyone else — they won't see it listed at all.",
    icon: LockSimpleIcon
  }
];

/**
 * The visibility switch, as two explicit cards rather than a toggle.
 *
 * A toggle would need a label that reads correctly in both states, and every
 * phrasing of that lost something ("Restricted" doesn't say restricted to whom).
 * Two cards let each option state its own consequence, which is the thing an admin
 * is actually deciding between.
 *
 * Drawn as reference-app `src/views/parts/HomeAccess.tsx` draws its copy of this
 * dialog: tiles, the chosen one on the selected fill with a stronger edge and a check.
 */
export function VisibilityChoice({
  value,
  onChange
}: {
  value: AppVisibility;
  onChange: (v: AppVisibility) => void;
}) {
  return (
    <fieldset className='flex flex-col gap-3'>
      <legend className={cn("mb-3", eyebrow)}>Visibility</legend>
      <div className='grid gap-2 sm:grid-cols-2'>
        {OPTIONS.map((option) => {
          const selected = value === option.value;
          const Icon = option.icon;
          return (
            <label
              key={option.value}
              className={cn(
                tile,
                "relative flex cursor-pointer flex-col gap-1.5 p-3 transition-colors",
                // The ring follows the radio's keyboard focus only.
                "has-[:focus-visible]:ring-[1.5px] has-[:focus-visible]:ring-muted-foreground",
                selected ? "border-border-strong bg-row-selected" : "hover:bg-row-hover"
              )}
            >
              <input
                type='radio'
                name='app-visibility'
                value={option.value}
                checked={selected}
                onChange={() => onChange(option.value)}
                className='sr-only'
                data-testid={`app-access-visibility-${option.value}`}
              />
              <div className='flex items-center gap-2'>
                <Icon
                  className={cn(
                    iconControl,
                    selected ? "text-foreground" : "text-muted-foreground"
                  )}
                  aria-hidden
                />
                <span className={cn("font-medium text-foreground", textMd)}>{option.label}</span>
                {selected && (
                  <CheckIcon className={cn(iconControl, "ml-auto text-foreground")} aria-hidden />
                )}
              </div>
              <p className={note}>{option.detail}</p>
            </label>
          );
        })}
      </div>
    </fieldset>
  );
}
