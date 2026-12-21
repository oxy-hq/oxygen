import { AdminAsync } from "@/pages/admin/components/AdminAsync";
import { AdminSelect } from "@/pages/admin/components/AdminSelect";
import type { HeatmapDevice, HeatmapScreen } from "@/services/api/appHeatmaps";
import type { CustomApp } from "@/types/apps";
import { environmentLabel } from "../../../AppDetail/components/Secrets/environmentLabel";
import { ConsolePanel } from "../../../ConsolePanel";
import { Column, type Scope, TwoColumns } from "../../pages/layout";
import { SegmentToggle } from "../SegmentToggle";
import { NoClicks, ReplayStoreMissing } from "../SessionsEmpty";
import { type ReplayWindow, WINDOWS, windowOf } from "../windows";
import { ElementsTable } from "./ElementsTable";
import { HeatmapPage } from "./HeatmapPage";
import { ScrollReach } from "./ScrollReach";
import { useHeatmapsView } from "./useHeatmapsView";

const DEVICES: readonly { value: HeatmapDevice; label: string }[] = [
  { value: "any", label: "Any" },
  { value: "phone", label: "Phone" },
  { value: "tablet", label: "Tablet" },
  { value: "desk", label: "Desk" }
];

const plural = (n: number, noun: string) => `${n.toLocaleString()} ${noun}${n === 1 ? "" : "s"}`;

type View = ReturnType<typeof useHeatmapsView>;

/**
 * Where people click on a screen and how far down it they get, from the clicks and
 * scrolls the recorder keeps. Per device band, because a responsive page lays out
 * differently on a phone and a desk, and a phone's clicks over a desk layout land on
 * the wrong things.
 */
export const HeatmapsTab = ({
  app,
  environment,
  scope
}: {
  app: CustomApp;
  environment: string;
  scope: Scope;
}) => {
  const view = useHeatmapsView(app, environment);
  return (
    <div className='flex flex-col gap-3' data-testid='admin-app-heatmaps'>
      <ConsolePanel
        id='heatmaps'
        title='Heatmaps'
        scope={scope}
        info='Clicks and scroll depth per screen, from recorded sessions. Devices are bands of the viewport width: phone under 600 px, tablet to 1199, desk from 1200.'
        actions={<HeatmapPickers view={view} />}
      >
        <ScreensBody view={view} environment={environment} />
      </ConsolePanel>
      {view.path && !view.storeMissing ? (
        <HeatmapPanels app={app} environment={environment} heatmap={view.heatmap} />
      ) : null}
    </div>
  );
};

/** The device band and the window, in the panel's header. */
const HeatmapPickers = ({ view }: { view: View }) => (
  <>
    <SegmentToggle
      value={view.device}
      options={DEVICES}
      onChange={view.setDevice}
      label='Device'
      testId='admin-app-heatmaps-device'
    />
    <SegmentToggle
      value={view.range.value}
      options={WINDOWS}
      onChange={(hours) => view.setRange(windowOf(hours))}
      label='Window'
      testId='admin-app-heatmaps-window'
    />
  </>
);

/** The screens clicked on, or why there are none: no store, or no clicks in the window. */
const ScreensBody = ({ view, environment }: { view: View; environment: string }) =>
  view.storeMissing ? (
    <div className='-m-3'>
      <ReplayStoreMissing />
    </div>
  ) : (
    <AdminAsync
      query={view.screens}
      noun='the screens people clicked on'
      rows={1}
      isEmpty={(list) => list.length === 0}
      empty={<NoClicksHere environment={environment} range={view.range} />}
    >
      {(list) => <ScreenPicker screens={list} value={view.path} onChange={view.setPicked} />}
    </AdminAsync>
  );

const NoClicksHere = ({ environment, range }: { environment: string; range: ReplayWindow }) => (
  <div className='-m-3'>
    <NoClicks where={environmentLabel(environment).toLowerCase()} windowPhrase={range.phrase} />
  </div>
);

/** One screen's click map, beside its most-clicked elements and its scroll reach. */
const HeatmapPanels = ({
  app,
  environment,
  heatmap
}: {
  app: CustomApp;
  environment: string;
  heatmap: View["heatmap"];
}) => (
  <TwoColumns>
    <ConsolePanel
      id='heatmap-page'
      title='Click map'
      info='The page drawn from the recording in which this screen was tallest when clicked, at its full length, with the clicks of the window in its busiest scrolling region over it: the hotter, the more clicks. Clicks in other regions and on fixed bars are counted under the map.'
    >
      <AdminAsync query={heatmap} noun='the click map' rows={4}>
        {(data) => <HeatmapPage app={app} environment={environment} heatmap={data} />}
      </AdminAsync>
    </ConsolePanel>
    <Column>
      <ConsolePanel
        id='heatmap-elements'
        title='Most-clicked elements'
        info='Each element by the name the app gives it (data-oxy-click), its test id or id, else its tag, up to two classes and its place among like siblings, with its two nearest ancestors. Never its text. Counted in every region; a row says how many of its clicks are not on the map.'
      >
        <AdminAsync query={heatmap} noun='the most-clicked elements' rows={3}>
          {(data) => <ElementsTable elements={data.elements} />}
        </AdminAsync>
      </ConsolePanel>
      <ConsolePanel
        id='heatmap-scroll'
        title='Scroll reach'
        info='% of visits that got this far: each bar is the share of visits to this screen that scrolled past that tenth of the page.'
      >
        <AdminAsync query={heatmap} noun='how far people scrolled' rows={2}>
          {(data) => <ScrollReach reach={data.scrollReach} reports={data.scrollReports} />}
        </AdminAsync>
      </ConsolePanel>
    </Column>
  </TwoColumns>
);

/** Which screen to draw, the busiest first, with how often it was clicked. */
const ScreenPicker = ({
  screens,
  value,
  onChange
}: {
  screens: HeatmapScreen[];
  value: string | null;
  onChange: (path: string) => void;
}) => (
  <div className='flex flex-wrap items-center gap-2 text-xs'>
    <span className='text-[10px] text-muted-foreground uppercase tracking-[0.16em]'>Screen</span>
    <AdminSelect
      value={value ?? ""}
      onChange={onChange}
      mono
      label='Screen'
      testId='admin-app-heatmaps-screen'
      options={screens.map((s) => ({
        value: s.path,
        label: `${s.path} · ${plural(s.clicks, "click")}, ${plural(s.sessions, "session")}`
      }))}
    />
  </div>
);
