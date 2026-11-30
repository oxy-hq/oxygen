import { WarningCircleIcon, XIcon } from "@phosphor-icons/react";
import type { ReactNode } from "react";
import { Button } from "@/components/ui/shadcn/button";
import { cn } from "@/libs/shadcn/utils";

interface ErrorAlertProps {
  title?: string;
  message?: ReactNode;
  icon?: ReactNode;
  actions?: ReactNode;
  children?: ReactNode;
  className?: string;
  onDismiss?: () => void;
}

const ErrorAlert = ({
  title,
  message,
  icon,
  actions,
  children,
  className,
  onDismiss
}: ErrorAlertProps) => {
  const iconElement = icon ?? <WarningCircleIcon className='mt-0.5 h-4 w-4 shrink-0 text-error' />;

  return (
    <div
      role='alert'
      className={cn(
        "flex items-start gap-2 rounded-md border border-error bg-error/10 p-3 text-left text-destructive",
        className
      )}
    >
      {iconElement}
      <div className='min-w-0 flex-1'>
        {title && <p className='text-error text-md'>{title}</p>}
        {children ?? (
          <>
            {message && <div className={cn(title && "mt-0.5", "text-md")}>{message}</div>}
            {actions && <div className='mt-2'>{actions}</div>}
          </>
        )}
      </div>
      {onDismiss && (
        <Button
          variant='ghost'
          size='icon'
          className='h-6 w-6 shrink-0 text-muted-foreground hover:text-foreground'
          onClick={onDismiss}
          aria-label='Dismiss error'
        >
          <XIcon className='h-3 w-3' />
        </Button>
      )}
    </div>
  );
};

export default ErrorAlert;
