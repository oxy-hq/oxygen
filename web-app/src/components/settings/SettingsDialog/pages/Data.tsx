import { PartStack } from "../components/PartStack";
import Airhouse from "../sections/workspace/Airhouse";
import Databases from "../sections/workspace/Databases";
import Oltp from "../sections/workspace/Oltp";

/**
 * Data & integrations → Data: where the org's data lives. Was three short pages — Airhouse,
 * App database and Warehouse connections — each mostly connection details.
 */
export default function DataPage() {
  return (
    <PartStack
      section='workspace.airhouse'
      render={{
        warehouse: () => <Airhouse />,
        app_database: () => <Oltp />,
        external: () => <Databases />
      }}
    />
  );
}
