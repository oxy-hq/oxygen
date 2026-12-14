import { CloudSlashIcon, FilmStripIcon, FireIcon } from "@phosphor-icons/react";
import { AdminEmptyState } from "@/pages/admin/components/AdminEmptyState";
import { CommandSnippet } from "@/pages/admin/components/CommandSnippet";

/** What `oxy-app.json` needs for the platform to record an app's sessions. */
const TURN_ON = '"insights": { "replay": true }';

/** A 501: this deployment keeps no recordings at all, whatever an app asks for. */
export const ReplayStoreMissing = () => (
  <AdminEmptyState
    icon={CloudSlashIcon}
    className='m-3'
    title='Session capture needs the observability store.'
    description='This deployment has no observability store (ClickHouse) configured, so recorded sessions have nowhere to go.'
    data-testid='admin-app-sessions-unconfigured'
  />
);

/**
 * Nothing recorded in the window. Recording is off until the app turns it on, so the
 * empty state says how, and what it never captures.
 */
export const NoSessions = ({ where, windowPhrase }: { where: string; windowPhrase: string }) => (
  <AdminEmptyState
    icon={FilmStripIcon}
    className='m-3'
    title={`No sessions recorded in ${where} in the last ${windowPhrase}.`}
    description='Recording is off until the app turns it on: add this to oxy-app.json and republish.'
    action={
      <div className='flex max-w-md flex-col items-center gap-2'>
        <CommandSnippet command={TURN_ON} className='w-full max-w-xs' />
        <p className='text-muted-foreground text-xs'>
          Inputs are always masked. <code className='font-mono'>"mask": [selectors]</code> and{" "}
          <code className='font-mono'>"block": [selectors]</code> beside{" "}
          <code className='font-mono'>"replay"</code>, or{" "}
          <code className='font-mono'>data-oxy-mask</code> /{" "}
          <code className='font-mono'>data-oxy-block</code> on an element, hide its text or the
          whole element before anything leaves the browser.
        </p>
      </div>
    }
    data-testid='admin-app-sessions-empty'
  />
);

/** No clicks in the window: a heatmap is made of recorded sessions, so it says how to record. */
export const NoClicks = ({ where, windowPhrase }: { where: string; windowPhrase: string }) => (
  <AdminEmptyState
    icon={FireIcon}
    className='m-3'
    title={`No clicks recorded in ${where} in the last ${windowPhrase}.`}
    description='Heatmaps are drawn from session replay: an app records the clicks and scrolls they are made of once it turns recording on in oxy-app.json and republishes.'
    action={<CommandSnippet command={TURN_ON} className='w-full max-w-xs' />}
    data-testid='admin-app-heatmaps-empty'
  />
);
