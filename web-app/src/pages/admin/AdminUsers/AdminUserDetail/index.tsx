import { useParams } from "react-router-dom";
import { useAdminUserDetail } from "@/hooks/api/adminTenants/useAdminUsers";
import { AdminAsync } from "../../components/AdminAsync";
import { UserDetailBody } from "./components/UserDetailBody";

/**
 * `/admin/users/:userId` — full-page operator surface for one user.
 * Mirror of `AdminOrgDetail` for the user axis. Cross-links every
 * org membership to its org detail page and every workspace membership
 * to its workspace detail page, so an operator chasing a permissions
 * question can traverse the tenant graph without going back to a list.
 */
export default function AdminUserDetail({
  userId: userIdProp,
  embedded = false
}: {
  userId?: string;
  embedded?: boolean;
} = {}) {
  const { userId: userIdParam = "" } = useParams<{ userId: string }>();
  const userId = userIdProp ?? userIdParam;
  const user = useAdminUserDetail(userId);
  const detail = user.data;

  // Nothing below renders without the user, so the gate is the whole page. It used to be
  // `isLoading || !detail` around a spinner, which meant a *failed* fetch span forever —
  // an outage and a slow network looked identical, with no way back but a page reload.
  // `AdminAsync` tells them apart and offers a Retry; the guard covers every non-success
  // state, so its render callback is unreachable.
  if (!detail) {
    return (
      <div className={embedded ? "p-4" : "mx-auto max-w-7xl p-6 lg:px-10 lg:py-10"}>
        <AdminAsync query={user} noun='this user' rows={4}>
          {() => null}
        </AdminAsync>
      </div>
    );
  }

  return <UserDetailBody detail={detail} embedded={embedded} />;
}
