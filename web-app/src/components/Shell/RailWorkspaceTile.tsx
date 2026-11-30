import { useState } from "react";
import { workspaceLogoUrl } from "@/components/Shell/logoUrl";
import { cn } from "@/libs/shadcn/utils";
import useCurrentOrg from "@/stores/useCurrentOrg";
import useCurrentWorkspace from "@/stores/useCurrentWorkspace";

/** Rail-top workspace identity: the org logo when present, the
 *  name initial otherwise. Pure branding. No `title`: the name is beside it
 *  wherever it is drawn open (the rail's head, the nav sheet's), and closed it
 *  is the rail's toggle, whose own hint would sit under a native tooltip. */
export function RailWorkspaceTile({ className }: { className?: string } = {}) {
  const { workspace } = useCurrentWorkspace();
  const orgUpdatedAt = useCurrentOrg((s) => s.org?.updated_at);
  const [logoFailed, setLogoFailed] = useState(false);

  const name = workspace?.name ?? "";
  const showLogo = !!workspace?.id && !logoFailed;

  return (
    <span
      data-testid='rail-workspace'
      // The tint backs the letter fallback; a real logo (often a transparent
      // PNG) sits on its own, so the fill would show through as a grey square.
      className={cn(
        "flex h-8 w-8 items-center justify-center overflow-hidden rounded-md",
        !showLogo && "bg-status-neutral-bg",
        className
      )}
    >
      {showLogo && workspace ? (
        <img
          src={workspaceLogoUrl(workspace.id, orgUpdatedAt)}
          alt={name}
          onError={() => setLogoFailed(true)}
          className='h-full w-full object-contain'
        />
      ) : (
        <span className='font-bold text-foreground text-xs'>{name.slice(0, 1).toUpperCase()}</span>
      )}
    </span>
  );
}
