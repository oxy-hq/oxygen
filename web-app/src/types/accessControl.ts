/**
 * The access control plane's wire types: the role catalog, one person's whole access,
 * the "can they?" explanation and an app's audience.
 *
 * Every field the newest server added is optional here, so an older server renders "—"
 * rather than crashing a page.
 */
import type { PlatformRoleId } from "./access";

export interface CatalogRole {
  id: PlatformRoleId | string;
  label: string;
  summary: string;
  /** Whether a person can be given it (a role the platform assigns itself cannot). */
  grantable: boolean;
  /** The ids of the capabilities the role holds. */
  capabilities: string[];
}

export interface CatalogCapability {
  id: string;
  label: string;
  summary: string;
  /** A partner can hold it too. */
  partner?: boolean;
}

export type ExplainTargetKind = "platform" | "org" | "workspace" | "app";

export interface CatalogAction {
  id: string;
  /** What the action is about. `other` cannot be explained here. */
  target: ExplainTargetKind | "other";
}

export interface AccessCatalog {
  roles: CatalogRole[];
  capabilities: CatalogCapability[];
  actions: CatalogAction[];
}

export type ExplainEnvironment = "production" | "staging";

export interface ExplainRequest {
  user_id: string;
  action: string;
  target: { kind: ExplainTargetKind; id: string | null };
  environment?: ExplainEnvironment | null;
}

export interface ExplainFact {
  fact: string;
  label: string;
}

export interface ExplainResult {
  allowed: boolean;
  action: string;
  ring: string;
  /** The one sentence on who the ring admits. */
  admits?: string;
  necessary?: ExplainFact[];
  sufficient?: ExplainFact[];
  blocked_by?: ExplainFact[];
  holds?: ExplainFact[];
  caveats?: string[];
}

export interface AccessOrgRef {
  id: string;
  name: string;
}

export interface UserPlatformAccess {
  role: string;
  role_label?: string;
  scope_all: boolean;
  scope_orgs?: AccessOrgRef[];
  capabilities?: string[];
  expires_at?: string | null;
  expired?: boolean;
}

export interface UserPartnerAccess {
  partner_id: string;
  partner_name: string;
  capabilities?: string[];
  client_orgs?: number;
}

export type AppVia = "officer" | "direct" | "team" | "open";

export interface UserAppAccess {
  app_id: string;
  name: string;
  slug: string;
  visibility: "org" | "members";
  role: "admin" | "member" | null;
  via?: AppVia[];
}

export interface UserWorkspaceAccess {
  id: string;
  name: string;
  role: string;
  /** Whether the role comes from the org role or a workspace override. */
  source: "org" | "override";
}

export interface UserPosition {
  role_id: string;
  name: string;
  scope: string;
  location_id?: string | null;
  location_name?: string | null;
}

export interface UserOrgAccess {
  org_id: string;
  org_name: string;
  role: "owner" | "admin" | "member";
  workspaces?: UserWorkspaceAccess[];
  factory_workspaces?: string[];
  teams?: { id: string; name: string }[];
  positions?: UserPosition[];
  apps?: UserAppAccess[];
}

export interface UserFrontlineAccess {
  org_id: string;
  org_name: string;
  status: string;
  apps?: { app_id: string; name: string }[];
}

export interface UserTokenSummary {
  total: number;
  live: number;
  platform?: number;
  partner?: number;
  last_used_at?: string | null;
}

export interface UserAssumeSession {
  org_id: string;
  org_name: string;
  started_at: string;
  expires_at: string;
}

export interface UserAccess {
  user: {
    id: string;
    email: string;
    name: string | null;
    status: string;
    last_login_at?: string | null;
  };
  is_global_owner?: boolean;
  platform?: UserPlatformAccess | null;
  partners?: UserPartnerAccess[];
  orgs?: UserOrgAccess[];
  frontline?: UserFrontlineAccess[];
  tokens?: UserTokenSummary | null;
  assume?: UserAssumeSession[];
}

export type AudienceViaKind = AppVia;

export interface AudienceVia {
  kind: AudienceViaKind;
  team_id?: string;
  team_name?: string;
  role: "admin" | "member";
}

export interface AudiencePerson {
  user_id: string;
  name: string;
  email: string | null;
  kind: "member" | "frontline";
  org_role: "owner" | "admin" | "member" | null;
  app_role: "admin" | "member";
  via?: AudienceVia[];
}

export interface AppAudience {
  visibility: "org" | "members";
  total: number;
  truncated: boolean;
  people: AudiencePerson[];
}
