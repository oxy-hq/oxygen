import { type ReactNode, useState } from "react";
import { cn } from "@/libs/shadcn/utils";
import { apiBaseURL } from "@/services/env";
import type { Organization } from "@/types/organization";

/** URL of an org's uploaded logo (`GET /orgs/{id}/logo`, any member). Pass
 *  `version` (the org's `updated_at`) to bust the cache after an upload or
 *  remove. Keyed by org, so it also reaches an org with no workspace yet. */
export const orgLogoUrl = (orgId: string, version?: string) => {
  const base = `${apiBaseURL}/orgs/${orgId}/logo`;
  return version ? `${base}?v=${encodeURIComponent(version)}` : base;
};

type LogoOrg = Pick<Organization, "id" | "name" | "updated_at" | "has_logo">;

/**
 * An org's mark: its uploaded logo, or the name initial when it has none. The
 * ONE way a member-facing surface draws an org (switchers, settings, the setup
 * screen), so the same org never reads as a logo in one place and a letter in
 * the next. Size and corner radius come from `className`.
 *
 * `has_logo: false` skips the request; an absent flag (an org shape that does
 * not carry it) tries the image and falls back if it fails.
 */
export function OrgLogo({
  org,
  className,
  fallback
}: {
  org: LogoOrg;
  className?: string;
  /** Drawn in place of the name initial when there is no logo. */
  fallback?: ReactNode;
}) {
  const src = org.has_logo === false ? null : orgLogoUrl(org.id, org.updated_at);
  // The URL that failed, not a flag: a new upload changes the URL and so gets
  // its own try without anything having to reset this.
  const [failedSrc, setFailedSrc] = useState<string | null>(null);
  const showLogo = src !== null && failedSrc !== src;

  return (
    <span
      data-testid='org-logo'
      data-logo={showLogo ? "image" : "initial"}
      // The tint backs the letter; a real logo (often a transparent PNG) sits
      // on its own, so the fill would show through as a tinted square.
      className={cn(
        "flex size-6 shrink-0 items-center justify-center overflow-hidden rounded font-bold text-foreground text-xs",
        !showLogo && "bg-status-neutral-bg",
        className
      )}
    >
      {showLogo ? (
        <img
          src={src}
          // Decorative: the org's name is always written beside it.
          alt=''
          onError={() => setFailedSrc(src)}
          className='size-full object-contain'
        />
      ) : (
        (fallback ?? org.name.slice(0, 1).toUpperCase())
      )}
    </span>
  );
}
