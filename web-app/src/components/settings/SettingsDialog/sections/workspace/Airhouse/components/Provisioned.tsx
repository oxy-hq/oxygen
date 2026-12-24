import type { AirhouseConnectionInfo } from "@/services/api/airhouse";
import { CatalogIndexes } from "./CatalogIndexes";
import { ConnectionDetails } from "./ConnectionDetails";
import { DuckDbAccess } from "./DuckDbAccess";

interface Props {
  connection: AirhouseConnectionInfo;
  workspaceId: string | undefined;
  /** Whether the caller may see the admin-only catalog indexes. */
  canProvision: boolean;
}

/** What a provisioned workspace shows: how to connect, and its indexes. */
export const Provisioned = ({ connection, workspaceId, canProvision }: Props) => (
  <>
    <ConnectionDetails connection={connection} />
    {/* Only where the deployment has a Quack endpoint; whether its Airhouse
        serves it is known once a credential is minted. */}
    {connection.quack && <DuckDbAccess workspaceId={workspaceId} />}
    {/* Both catalog-index routes are org-admin-gated server-side
        (`require_workspace_admin`), the GET included — so a non-admin can't
        read this state at all. Rendering it anyway fired a 403 on every
        open and tripped the global denial toast. */}
    {workspaceId && canProvision && <CatalogIndexes workspaceId={workspaceId} />}
  </>
);
