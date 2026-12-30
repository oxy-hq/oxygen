/**
 * The stores of the organization, for an app that reads its list of places.
 * They are the stores of the made-up world, so the app's own rows, which come
 * from there too, say where something happened by an id the list has.
 */

import { LOCAL_IDS } from "../local-app/answers.js";
import type { LocalApp } from "../local-app/app.js";
import { uuidFor } from "./own-tables-fit.js";
import type { World } from "./world.js";

export interface Place {
  /** What the rows of the app call it. */
  id: string;
  name: string;
}

const MANY = 12;

/** Whether a function of `app` reads the organization's places. */
const readsPlaces = ({ manifest }: LocalApp): boolean =>
  Object.values((manifest.functions ?? {}) as Record<string, { org?: { read?: boolean } }>).some(
    (declared) => declared?.org?.read
  );

/** The organization's stores, out of the made-up world; none when `app` never asks. */
export async function placesFor(app: LocalApp, world: World): Promise<Place[]> {
  if (!readsPlaces(app)) return [];
  const column = { type: "string" as const, nullable: false };
  const rows = await world.rowsFor(
    {
      name: "locations",
      columns: [
        { ...column, name: "location_id", unique: true },
        { ...column, name: "location_name" }
      ],
      primaryKey: ["location_id"],
      references: []
    },
    MANY
  );
  return rows.map((row) => ({ id: String(row.location_id), name: String(row.location_name) }));
}

/** Before any day `--today` is likely to name. */
const SINCE = "2020-01-06T09:00:00Z";
const ROLE = "Store manager";

/** A place as the organization's list has it. */
export const placeCalled = ({ id, name }: Place) => ({
  id: uuidFor(id),
  org_id: LOCAL_IDS.orgId,
  name,
  kind: "store",
  status: "open",
  // The day of the made-up data is the day in UTC.
  timezone: "UTC",
  external_id: id,
  external_ids: {},
  created_at: SINCE,
  updated_at: SINCE
});

/** `person` as the manager of a place. */
export const managerOf = ({ id, name }: Place, person: { id: string; name: string }) => ({
  id: uuidFor(`${id} ${ROLE}`),
  user_id: person.id,
  user_name: person.name,
  user_kind: "member",
  role_id: uuidFor(ROLE),
  role_name: ROLE,
  role_scope: "location",
  location_id: uuidFor(id),
  location_name: name,
  created_at: SINCE
});
