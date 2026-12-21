import { CircleNotchIcon } from "@phosphor-icons/react";

/**
 * What a settings page draws while the org or workspace it reads is still arriving.
 *
 * Pages that need the workspace used to render nothing until it landed, which on a cold load
 * of Data or My activity was a blank pane for several seconds: indistinguishable from broken.
 */
export function SectionLoading() {
  return (
    <div className='flex items-center justify-center py-12' data-testid='settings-section-loading'>
      <CircleNotchIcon className='size-5 animate-spin text-muted-foreground' aria-hidden />
      <span className='sr-only'>Loading</span>
    </div>
  );
}
