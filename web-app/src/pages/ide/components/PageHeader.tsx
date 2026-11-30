import type { Icon as PhosphorIcon } from "@phosphor-icons/react";
import { cn } from "@/libs/shadcn/utils";

interface PageHeaderProps {
  icon?: PhosphorIcon;
  iconNode?: React.ReactNode;
  title: React.ReactNode;
  actions?: React.ReactNode;
  className?: string;
}

export default function PageHeader({
  icon: Icon,
  iconNode,
  title,
  actions,
  className
}: PageHeaderProps) {
  return (
    <div
      className={cn(
        // Wraps so a narrow window puts the actions under the title instead of cutting them.
        "flex flex-wrap items-center justify-between gap-x-3 gap-y-1 border-border-subtle border-b bg-background px-4 py-1",
        className
      )}
    >
      <div className='flex min-h-8 items-center gap-3'>
        {iconNode ?? (Icon && <Icon className='h-4 w-4 text-subtle-foreground' />)}
        <h1 className='whitespace-nowrap font-semibold text-md'>{title}</h1>
      </div>
      {actions && <div className='flex flex-wrap items-center gap-3'>{actions}</div>}
    </div>
  );
}
