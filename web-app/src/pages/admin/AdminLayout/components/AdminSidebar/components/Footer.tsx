import { GearIcon, SignOutIcon } from "@phosphor-icons/react";
import { Link } from "react-router-dom";
import { AccountTrigger } from "@/components/Shell/RailUserMenu";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger
} from "@/components/ui/shadcn/dropdown-menu";
import { useAuth } from "@/contexts/AuthContext";
import useCurrentUser from "@/hooks/api/users/useCurrentUser";
import ROUTES from "@/libs/utils/routes";
import { adminSettingsReachable } from "@/pages/admin/AdminLayout/adminNav";
import type { UserInfo } from "@/types/auth";

function useLocalUserInfo(): UserInfo | null {
  const { getUser } = useAuth();
  try {
    return JSON.parse(getUser() || "null");
  } catch {
    return null;
  }
}

/**
 * The rail's account menu, drawn as the product rail draws it (`RailUserMenu`'s
 * `AccountTrigger`): open, a row with the avatar in the marks' column and the person's
 * name; closed, the avatar alone. The menu is the console's: Settings, Log out.
 */
export function Footer({ open = true }: { open?: boolean } = {}) {
  const { logout } = useAuth();
  const currentUser = useLocalUserInfo();
  // Standing comes from `GET /user`, the same read the rail above filters on — the
  // locally stored login response carries neither `is_owner` nor the capability list.
  // Settings is offered only to someone who can use it: its one preference sits behind
  // `operate_platform`, so an App Operator following the link would land on a 403.
  const { data: user } = useCurrentUser();
  const canUseSettings = adminSettingsReachable({
    isOwner: user?.is_owner ?? false,
    capabilities: user?.platform_capabilities ?? []
  });

  const email = currentUser?.email ?? "guest@oxy.local";
  const name = currentUser?.name ?? "";
  const picture = currentUser?.picture;
  const isGuest = !currentUser;

  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <AccountTrigger
          open={open}
          profile={{ name: name || email.split("@")[0], email, picture }}
          data-testid='admin-sidebar-user-menu'
        />
      </DropdownMenuTrigger>

      {!isGuest && (
        // Beside the rail, as the product rail's menu opens.
        <DropdownMenuContent side='right' align='end' className='min-w-48'>
          {canUseSettings && (
            // A real link, so it can be opened in a new tab like the rail entries.
            <DropdownMenuItem asChild className='cursor-pointer'>
              <Link to={ROUTES.ADMIN.SETTINGS} data-testid='admin-sidebar-settings'>
                <GearIcon className='h-4 w-4' />
                <span>Settings</span>
              </Link>
            </DropdownMenuItem>
          )}
          <DropdownMenuItem
            className='cursor-pointer text-destructive focus:text-destructive'
            onClick={logout}
            data-testid='admin-sidebar-logout'
          >
            <SignOutIcon className='h-4 w-4' />
            <span>Log out</span>
          </DropdownMenuItem>
        </DropdownMenuContent>
      )}
    </DropdownMenu>
  );
}
