import { ShieldCheckIcon } from "@phosphor-icons/react";
import { Badge } from "@/components/ui/shadcn/badge";
import type { OrgRole } from "@/types/organization";

export function RoleBadge({ role }: { role: OrgRole }) {
  if (role === "owner") {
    return (
      <Badge variant='neutral'>
        <ShieldCheckIcon className='h-3 w-3' />
        Owner
      </Badge>
    );
  }
  if (role === "admin") {
    return (
      <Badge variant='neutral'>
        <ShieldCheckIcon className='h-3 w-3' />
        Admin
      </Badge>
    );
  }
  return (
    <Badge variant='outline' className='text-muted-foreground'>
      Member
    </Badge>
  );
}
