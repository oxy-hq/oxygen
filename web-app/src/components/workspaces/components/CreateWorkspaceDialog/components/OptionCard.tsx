import type React from "react";

interface Props {
  label: string;
  icon: React.ReactNode;
  title: string;
  description: string;
  badge?: string;
  onClick: () => void;
  testId?: string;
}

export function OptionCard({ label, icon, title, description, badge, onClick, testId }: Props) {
  return (
    <button
      type='button'
      onClick={onClick}
      data-testid={testId}
      className='group flex items-center gap-4 rounded-lg border border-border bg-transparent px-4 py-3.5 text-left transition-all hover:border-border-strong hover:bg-row-hover'
    >
      <span className='shrink-0 font-mono text-muted-foreground/50 text-2xs tabular-nums'>
        {label}
      </span>
      <div className='flex min-w-0 flex-1 flex-col gap-0.5'>
        <div className='flex items-center gap-2'>
          <span className='font-medium text-foreground text-md'>{title}</span>
          {badge && (
            <span className='rounded-full bg-status-neutral-bg px-2 py-0.5 font-medium text-2xs text-status-neutral'>
              {badge}
            </span>
          )}
        </div>
        <span className='text-muted-foreground text-xs leading-relaxed'>{description}</span>
      </div>
      <span className='shrink-0 text-muted-foreground/30 transition-colors group-hover:text-muted-foreground'>
        {icon}
      </span>
    </button>
  );
}
