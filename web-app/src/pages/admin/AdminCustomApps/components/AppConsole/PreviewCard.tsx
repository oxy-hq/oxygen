import {
  ArrowSquareOutIcon,
  DeviceMobileIcon,
  GitBranchIcon,
  MonitorIcon,
  PulseIcon
} from "@phosphor-icons/react";
import { Link } from "react-router-dom";
import { Button } from "@/components/ui/shadcn/button";
import type { CustomApp } from "@/types/apps";
import { ConsolePanel } from "../ConsolePanel";

/**
 * The preview, demoted to a card.
 *
 * This is the visible shape of the direction's biggest call. The old detail gave a live
 * iframe of the customer's app **the entire stage** — it was the largest thing on screen —
 * and docked everything an operator came for into a side panel of collapsed accordions.
 * That inverted the surface's job: this is a staff console for running a fleet, not a
 * browser for viewing one app.
 *
 * So the preview is one panel among nine, and it ranks last in the right-hand column.
 * No iframe is rendered here: an embed pulls a full bundle, runs its JS, and re-becomes
 * the biggest thing on the page the moment anyone gives it height.
 *
 * **Demoted, not deleted — and the difference is a route, not a sentence.** An earlier
 * draft of this file claimed the full preview was "a tool reached from here" while
 * nothing in the app reached it, which left `AppDetail` and its 2,431 lines of
 * `LivePreview` / `DetailToolbar` alive only by their own tests. Both buttons below are
 * therefore load-bearing:
 *
 *   - **Inspect** opens the stage at `…/preview` — device frames, the draft/published
 *     channel toggle, and the request log, which is the only place in the product that
 *     shows what a custom app calls and what came back. That is a debugging tool, so it
 *     lives one click away rather than on the page you land on.
 *   - **Open** is the app itself, in a tab, where looking at an app belongs.
 */
export const PreviewCard = ({ app, servedAt }: { app: CustomApp; servedAt: string }) => (
  <ConsolePanel
    id='preview'
    title='Preview'
    info='Inspect opens the full preview stage: device sizes, the staging view, and the request log, the one place that shows what a custom app calls.'
    actions={
      <>
        <Button asChild variant='ghost' size='sm' className='h-6 gap-1 px-1.5 text-xs'>
          <Link
            to={`/admin/apps/${app.org_slug}/${app.slug}/preview`}
            data-testid='apps-console-preview-inspect'
          >
            <MonitorIcon className='size-3' />
            Inspect
          </Link>
        </Button>
        <Button asChild variant='ghost' size='sm' className='h-6 gap-1 px-1.5 text-xs'>
          <a
            href={servedAt}
            target='_blank'
            rel='noreferrer'
            data-testid='apps-console-preview-open'
          >
            Open
            <ArrowSquareOutIcon className='size-3' />
          </a>
        </Button>
      </>
    }
  >
    {/* Laid out for the full page width it now spans: the served URL takes the slack,
        and the space that would otherwise be empty says what `Inspect` is for. Naming
        the three tools is the point — the request log in particular is the only place
        the product shows what a custom app calls, and nobody would guess that from a
        button labelled "Inspect". */}
    <div className='flex flex-wrap items-center gap-x-6 gap-y-3'>
      {/* basis-64: when the tool list cannot fit beside it the list wraps below, instead
          of this block shrinking until its sentence is one word per line. */}
      <div className='flex min-w-0 flex-1 basis-64 items-center gap-3'>
        <div className='flex size-9 shrink-0 items-center justify-center border border-border/60 bg-muted/40 text-muted-foreground'>
          <MonitorIcon className='size-4' />
        </div>
        <div className='min-w-0'>
          <p className='truncate font-mono text-xs' title={servedAt}>
            {servedAt}
          </p>
        </div>
      </div>
      {/* `min-w-0`, not `shrink-0`: a list that cannot shrink cannot wrap its own items,
          and at 1440px with the rail open it pushed the console 19px past its pane. */}
      <ul className='flex min-w-0 flex-wrap items-center gap-x-4 gap-y-1 text-muted-foreground text-xs'>
        {[
          ["Device sizes", DeviceMobileIcon],
          ["Staging view", GitBranchIcon],
          ["Request log", PulseIcon]
        ].map(([label, Icon]) => (
          <li key={label as string} className='flex items-center gap-1.5'>
            <Icon className='size-3 shrink-0' />
            {label as string}
          </li>
        ))}
      </ul>
    </div>
    <p className='sr-only'>
      Preview for {app.name} in {app.org_slug}
    </p>
  </ConsolePanel>
);
