import { CaretLeftIcon } from "@phosphor-icons/react";
import { Link } from "react-router-dom";
import { Button } from "@/components/ui/shadcn/button";

export interface SettingsPageHeaderProps {
  /** "Settings", or the section's name once a phone is inside one. */
  title: string;
  /**
   * Set on a phone inside a section: an **absolute** link back to the list, so it can be
   * opened in a tab. Absolute because the leaf route is a splat, and React Router resolves
   * a relative link on one against the full pathname — `"."` was the section itself.
   */
  backHref?: string;
  /**
   * Keep the title for screen readers but draw no bar: on a wide screen the shell's top bar
   * already says "<Org> / Settings", and a second bar under it is the full-screen sheet
   * settings used to open as.
   */
  visuallyHidden?: boolean;
}

/**
 * The page's `h1`, and on a phone inside a section, the way back to the list.
 *
 * No close button: settings sits in the product's shell like the home does, and leaves the
 * same way, by the rail or the breadcrumb.
 *
 * Back is a `Link`, not a button calling `history.back()`: it names the list, so it behaves
 * the same whether you arrived by tapping a row or by following a link straight to a section —
 * the second case has no history to go back to.
 */
export function SettingsPageHeader({ title, backHref, visuallyHidden }: SettingsPageHeaderProps) {
  if (visuallyHidden) return <h1 className='sr-only'>{title}</h1>;
  return (
    <header className='flex h-12 shrink-0 items-center gap-1 border-border-subtle border-b px-3'>
      {backHref && (
        <Button variant='ghost' size='icon' asChild className='size-9 shrink-0'>
          <Link to={backHref} aria-label='Back to all settings'>
            <CaretLeftIcon className='size-5' />
          </Link>
        </Button>
      )}
      <h1 className='min-w-0 flex-1 truncate px-1 font-medium text-md'>{title}</h1>
    </header>
  );
}
