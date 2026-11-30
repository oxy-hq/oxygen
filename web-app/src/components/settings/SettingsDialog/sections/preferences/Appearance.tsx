import { MonitorIcon, MoonIcon, SunIcon } from "@phosphor-icons/react";
import { cn } from "@/libs/shadcn/utils";
import { chooseThemeMode } from "@/stores/themeSync";
import useTheme, { type ThemeMode } from "@/stores/useTheme";

const MODES: { value: ThemeMode; label: string; hint: string; icon: typeof SunIcon }[] = [
  { value: "light", label: "Light", hint: "Bright surfaces", icon: SunIcon },
  { value: "dark", label: "Dark", hint: "Dimmed surfaces", icon: MoonIcon },
  { value: "system", label: "System", hint: "Follow your OS", icon: MonitorIcon }
];

/** The person's light/dark mode. Signed in to a server, it is theirs, not the
 *  browser's: every custom app follows it, and changing it in an app changes it
 *  here (`stores/themeSync.ts`). In local mode it stays with this browser. */
export default function Appearance() {
  const mode = useTheme((s) => s.mode);

  return (
    <div className='flex flex-col gap-6'>
      <div className='grid max-w-xl grid-cols-3 gap-3'>
        {MODES.map(({ value, label, hint, icon: Icon }) => (
          <button
            key={value}
            type='button'
            onClick={() => chooseThemeMode(value)}
            data-active={mode === value}
            data-testid={`appearance-mode-${value}`}
            className={cn(
              "flex flex-col items-center gap-2 rounded-lg border p-4 text-md transition-colors",
              "hover:bg-row-hover",
              "data-[active=true]:border-border-strong data-[active=true]:bg-row-selected"
            )}
          >
            <Icon className='h-5 w-5 text-muted-foreground' />
            <span className='font-medium'>{label}</span>
            <span className='text-muted-foreground text-xs'>{hint}</span>
          </button>
        ))}
      </div>
    </div>
  );
}
