import { MonitorIcon } from "@phosphor-icons/react";
import { useEffect, useState } from "react";
import { Outlet, useNavigate } from "react-router-dom";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle
} from "@/components/ui/shadcn/alert-dialog";
import useSidebar from "@/components/ui/shadcn/sidebar-context";
import Header from "./Header";
import Sidebar from "./Sidebar";

const MobileIdeWarning = () => {
  const { isMobile } = useSidebar();
  const navigate = useNavigate();
  const [open, setOpenWarning] = useState(false);

  // Fire on every IDE entry so users see the warning each time they enter the
  // Developer Portal on a phone — sessionStorage-style "once per session"
  // suppression was confusing because the user lost track of the warning and
  // never saw it again after a single dismiss.
  useEffect(() => {
    if (!isMobile) return;
    setOpenWarning(true);
  }, [isMobile]);

  const handleContinue = () => {
    setOpenWarning(false);
  };

  const handleLeave = () => {
    setOpenWarning(false);
    navigate("/");
  };

  return (
    <AlertDialog open={open} onOpenChange={setOpenWarning}>
      {/* Portalled out of the Nexus subtree, so it carries the reference scope itself. */}
      <AlertDialogContent className='max-w-sm'>
        <AlertDialogHeader>
          <div className='mx-auto flex h-12 w-12 items-center justify-center rounded-full bg-muted text-foreground'>
            <MonitorIcon className='h-6 w-6' />
          </div>
          <AlertDialogTitle className='text-center'>
            Developer Portal is built for desktop
          </AlertDialogTitle>
          <AlertDialogDescription className='text-center'>
            The file editor, SQL workbench, and diagram tooling here aren't optimized for small
            screens. For the best experience, open Oxy on a larger device.
          </AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter className='flex-col gap-2 sm:flex-col sm:gap-2 sm:space-x-0'>
          <AlertDialogAction onClick={handleContinue}>Continue anyway</AlertDialogAction>
          <AlertDialogCancel onClick={handleLeave} className='mt-0'>
            Go back home
          </AlertDialogCancel>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
};

/**
 * Oxygen Nexus (the Developer Portal). The whole surface — its top bar, its rail
 * and every page it routes to — is drawn in the reference design language, the
 * same one the home, the shell and every custom app use; the scope is on `<body>`
 * (`styles/reference/theme.css`), so nothing here adds it.
 */
const Ide = () => (
  <>
    <div className='flex h-full flex-1 flex-col overflow-hidden bg-background'>
      <Header />
      <div className='flex flex-1 overflow-hidden'>
        <Sidebar />
        <Outlet />
      </div>
    </div>
    <MobileIdeWarning />
  </>
);

export default Ide;
