import { CircleNotchIcon, type IconProps } from "@phosphor-icons/react";
import { cn } from "@/libs/shadcn/utils";

function Spinner({ className, ...props }: IconProps) {
  return (
    <CircleNotchIcon
      role='status'
      aria-label='Loading'
      className={cn("size-4 animate-spin", className)}
      {...props}
    />
  );
}

export { Spinner };
