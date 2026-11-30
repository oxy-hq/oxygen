import { Avatar, AvatarFallback, AvatarImage } from "@/components/ui/shadcn/avatar";

function getAvatarInitials(nameOrEmail: string): string {
  return nameOrEmail
    .split(/[\s@.]+/)
    .filter(Boolean)
    .slice(0, 2)
    .map((p) => p[0].toUpperCase())
    .join("");
}

interface UserAvatarProps {
  name: string;
  email: string;
  picture?: string | null;
  className?: string;
}

/** Initials carry no status, so the fallback is the system's neutral identity tile. */
export function UserAvatar({
  name,
  email,
  picture,
  className = "size-8 rounded-lg"
}: UserAvatarProps) {
  const displayName = name || email.split("@")[0];
  const initials = getAvatarInitials(displayName);
  const fallbackClass = className.includes("rounded-md") ? "rounded-md" : "rounded-lg";

  return (
    <Avatar className={className}>
      <AvatarImage src={picture ?? undefined} alt={displayName} />
      <AvatarFallback
        className={`${fallbackClass} bg-status-neutral-bg font-semibold text-foreground text-2xs`}
      >
        {initials || "?"}
      </AvatarFallback>
    </Avatar>
  );
}
