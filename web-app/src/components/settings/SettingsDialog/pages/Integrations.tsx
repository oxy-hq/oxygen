import type { Organization } from "@/types/organization";
import { PartStack } from "../components/PartStack";
import Integration from "../sections/organization/Integration";
import Apps from "../sections/workspace/Apps";
import Connections from "../sections/workspace/Connections";

/**
 * Data & integrations → Integrations: every outside service linked to Oxygen. Was three
 * pages — GitHub and Slack, Data sources and API credentials — under labels that all meant
 * "an outside service is linked".
 */
export default function IntegrationsPage({ org }: { org: Organization | null }) {
  return (
    <PartStack
      section='organization.integration'
      render={{
        github_slack: () => org && <Integration org={org} />,
        data_sources: () => <Apps />,
        connected_apis: () => <Connections />
      }}
    />
  );
}
