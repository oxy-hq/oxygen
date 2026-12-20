import { useSearchParams } from "react-router-dom";
import { AdminDetailTabs } from "../components/AdminDetailTabs";
import { AdminPage } from "../components/AdminPage";
import { GrantsView } from "./pages/GrantsView";
import { RolesView } from "./pages/RolesView";
import { SessionsView } from "./pages/SessionsView";

const VIEWS = [
  { id: "grants", label: "Grants" },
  { id: "roles", label: "Roles" },
  { id: "sessions", label: "Sessions" }
] as const;

type ViewId = (typeof VIEWS)[number]["id"];

/** `?view=` names the view; anything else is the grants. */
const readView = (params: URLSearchParams): ViewId =>
  VIEWS.find((v) => v.id === params.get("view"))?.id ?? "grants";

/**
 * `/admin/app-admins` — management of **platform grants**.
 *
 * A grant is `(role × scope)`: which capabilities, over which organizations.
 * `Global Admin` reaches the whole console; `App Operator`
 * ships and develops custom apps and holds nothing else — no org deletion, member
 * management, or infrastructure.
 *
 * Open to anyone holding `manage_platform_grants` (the Owner, and Global Admins),
 * then bounded **per row**: a write is admissible only against a grant strictly
 * weaker than the writer's own, so nobody can widen themselves and only the Owner
 * can mint a peer. Rows the caller may not write arrive with `can_manage: false`
 * and stay listed, with a "Read-only" note where the controls would be — knowing who
 * holds staff standing is the point of this page. See `internal-docs/roles-and-authorization.md`.
 *
 * Replaces the env-var allow-list (now `OXY_GLOBAL_ADMINS`, formerly
 * `OXY_APP_ADMINS`), which can only ever seed an unbounded Global Admin. On
 * first boot the server seeds existing env entries; from then on this page is
 * the source of truth.
 */
export default function AdminAppAdmins() {
  const [params, setParams] = useSearchParams();
  const view = readView(params);
  const show = (next: ViewId) =>
    setParams(
      (prev) => {
        const out = new URLSearchParams(prev);
        if (next === "grants") out.delete("view");
        else out.set("view", next);
        return out;
      },
      { replace: true }
    );

  return (
    // `space-y-0`: the GrantForm card carries its own `mb-6`, so the kit's rhythm
    // would stack on top of it.
    <AdminPage
      width='wide'
      bodyClassName='space-y-0'
      description='Each grant is a role plus the organizations it reaches.'
      info='You can issue a grant weaker than your own, never one equal to it, so a grant can never widen itself. Only a Global Owner can add another Global Admin.'
      data-testid='admin-app-admins'
    >
      <div className='mb-4'>
        <AdminDetailTabs
          value={view}
          onChange={show}
          tabs={[...VIEWS]}
          testId='admin-app-admins-views'
        />
      </div>
      {view === "roles" ? <RolesView /> : view === "sessions" ? <SessionsView /> : <GrantsView />}
    </AdminPage>
  );
}
