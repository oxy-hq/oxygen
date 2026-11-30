import {
  ArrowsLeftRightIcon,
  BellIcon,
  DatabaseIcon,
  EnvelopeIcon,
  FlowArrowIcon,
  GlobeIcon,
  HardDriveIcon,
  HardDrivesIcon,
  KeyIcon,
  type Icon as PhosphorIcon,
  RadioButtonIcon,
  RowsIcon,
  SigmaIcon,
  TableIcon,
  UsersIcon,
  WarehouseIcon
} from "@phosphor-icons/react";

/** The glyph beside each call's family word. Shape, not colour, tells the
 *  families apart: a bar's colour is its status alone. */
const FAMILY_ICON: Record<string, PhosphorIcon> = {
  query: DatabaseIcon,
  query_stream: RowsIcon,
  fetch: GlobeIcon,
  semantic: SigmaIcon,
  airway: FlowArrowIcon,
  warehouse: WarehouseIcon,
  airhouse: WarehouseIcon,
  oltp: TableIcon,
  tx: ArrowsLeftRightIcon,
  secrets: KeyIcon,
  email: EnvelopeIcon,
  notify: BellIcon,
  storage: HardDriveIcon,
  org: UsersIcon,
  platform: HardDrivesIcon
};

export const familyIcon = (family: string): PhosphorIcon => FAMILY_ICON[family] ?? RadioButtonIcon;
