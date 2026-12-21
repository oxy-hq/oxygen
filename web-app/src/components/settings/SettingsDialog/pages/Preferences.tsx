import { PartStack } from "../components/PartStack";
import AccountNotifications from "../sections/account/Notifications";
import Appearance from "../sections/preferences/Appearance";

/** You → Preferences: the theme, then notifications. Appearance was a page of one control. */
export default function PreferencesPage() {
  return (
    <PartStack
      section='account.notifications'
      render={{
        appearance: () => <Appearance />,
        notifications: () => <AccountNotifications />
      }}
    />
  );
}
