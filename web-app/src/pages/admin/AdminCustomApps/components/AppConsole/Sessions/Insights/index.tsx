import type { CustomApp } from "@/types/apps";
import { type Scope, TwoColumns } from "../../pages/layout";
import { AskPanel } from "./AskPanel";
import { DigestPanel } from "./DigestPanel";

/**
 * What a model makes of the app's recorded sessions: a digest of a window, and answers
 * to questions about it, each citing the sessions that show it. A per-session summary
 * lives in the Recordings player.
 */
export const InsightsTab = ({
  app,
  environment,
  scope
}: {
  app: CustomApp;
  environment: string;
  scope: Scope;
}) => (
  <div data-testid='admin-app-insights'>
    <TwoColumns>
      <DigestPanel app={app} environment={environment} scope={scope} />
      <AskPanel app={app} environment={environment} scope={scope} />
    </TwoColumns>
  </div>
);
