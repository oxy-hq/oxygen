import { cn } from "@/libs/shadcn/utils";

/**
 * An on/off filter in a console panel's header ("Dead letters", "With problems"): one
 * button that stays pressed, inked solid while on, so a list that is narrowed says so.
 */
export const ConsoleToggle = ({
  pressed,
  onChange,
  testId,
  title,
  children
}: {
  pressed: boolean;
  onChange: (next: boolean) => void;
  testId: string;
  /** The longer name, on hover, when the label is a short form of it. */
  title?: string;
  children: string;
}) => (
  <button
    type='button'
    aria-pressed={pressed}
    onClick={() => onChange(!pressed)}
    data-testid={testId}
    title={title}
    className={cn(
      "h-7 border px-2 text-xs transition-colors focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring",
      pressed
        ? "border-foreground/30 bg-foreground text-background"
        : "border-border/60 text-muted-foreground hover:text-foreground"
    )}
  >
    {children}
  </button>
);
