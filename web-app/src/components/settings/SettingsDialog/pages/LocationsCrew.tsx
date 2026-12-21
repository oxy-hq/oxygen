import type { Organization, OrgRole } from "@/types/organization";
import { PartTabs } from "../components/PartTabs";
import OrgCrew from "../sections/organization/Crew";
import OrgLocations from "../sections/organization/Locations";
import OrgPositions from "../sections/organization/Positions";

interface LocationsCrewPageProps {
  org: Organization;
  viewerRole: OrgRole;
}

/**
 * Organization → Locations & crew: the places, the positions held at them, and the frontline
 * crew with their kiosks. Three pages before, though a location's positions are filled from
 * Locations and crew sign in at a location's kiosk: one setup, split three ways.
 */
export default function LocationsCrewPage({ org, viewerRole }: LocationsCrewPageProps) {
  return (
    <PartTabs
      section='organization.locations'
      render={{
        locations: () => <OrgLocations org={org} viewerRole={viewerRole} />,
        positions: () => <OrgPositions org={org} viewerRole={viewerRole} />,
        crew: () => <OrgCrew org={org} viewerRole={viewerRole} />
      }}
    />
  );
}
