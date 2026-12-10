// Ask Oxygen in `<OxyShell>`, behind the org's `app_shell_ask` flag (2.37.0).
//
// 2.34.0 took Ask out of the shell (no top-bar button, no ⌘K / Ctrl+K, no dock).
// It comes back exactly as it was before then, but only where the shell-context
// answer says `ask_enabled: true` (staff turn the flag on per org) AND the app
// binds an agent (`default_agent` in shell-context, else the manifest's
// `ask.agent`). Anything else, a server older than the field included, is
// 2.34.0's shell: no button, no dock, and no key listener, so ⌘K stays the app's.

import { useEffect, useState } from "react";
import type { OxyAppAskManifest } from "../custom-app/manifest-types";
import { AskDock } from "./AskDock";
import { cx } from "./cx";
import { OxyMark } from "./marks";
import type { ShellContextApp, ShellContextData } from "./shellContext";

export interface ShellAsk {
  /** The agent the dock asks; `undefined` when the shell offers no Ask. */
  agent: string | undefined;
  suggestions: string[];
  open: boolean;
  setOpen: (open: boolean) => void;
  toggle: () => void;
}

/** The agent Ask binds to, or `undefined` when the shell offers none here. */
export function shellAskAgent(
  data: ShellContextData | null,
  currentApp: ShellContextApp | undefined,
  manifestAsk: OxyAppAskManifest | undefined
): string | undefined {
  if (data?.ask_enabled !== true) return undefined;
  return currentApp?.default_agent ?? manifestAsk?.agent ?? undefined;
}

/**
 * Whether the shell offers Ask, and the dock's open state. The dock stays
 * mounted once offered so its transcript survives close/reopen; ⌘K / Ctrl+K
 * toggles it (the main web-app's binding) unless `askHotkey` is false.
 */
export function useShellAsk(
  data: ShellContextData | null,
  currentApp: ShellContextApp | undefined,
  manifestAsk: OxyAppAskManifest | undefined,
  askHotkey: boolean | undefined
): ShellAsk {
  const agent = shellAskAgent(data, currentApp, manifestAsk);
  const hotkey = askHotkey !== false;
  const suggestions = currentApp?.suggested_questions?.length
    ? currentApp.suggested_questions
    : (manifestAsk?.suggestedQuestions ?? []);
  const [open, setOpen] = useState(false);
  useEffect(() => {
    if (!agent || !hotkey) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key.toLowerCase() !== "k" || !(e.metaKey || e.ctrlKey)) return;
      e.preventDefault();
      setOpen((o) => !o);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [agent, hotkey]);
  return { agent, suggestions, open, setOpen, toggle: () => setOpen((o) => !o) };
}

/** The top bar's Ask Oxygen button, as before 2.34.0; nothing when the shell offers no Ask. */
export function AskButton({ ask }: { ask: ShellAsk }) {
  if (!ask.agent) return null;
  return (
    <button
      type='button'
      data-testid='ask-oxygen-button'
      onClick={ask.toggle}
      className={cx("oxy-askbtn", ask.open && "oxy-askbtn--open")}
    >
      <OxyMark className='oxy-askbtn__mark' />
      <span className='oxy-askbtn__label'>Ask Oxygen</span>
      <kbd className='oxy-askbtn__kbd'>⌘K</kbd>
    </button>
  );
}

/**
 * The Ask dock, a flex sibling of the content column: opening it compacts the
 * app (Cursor-style) rather than floating over it, matching the web-app
 * AskDock. Nothing when the shell offers no Ask.
 */
export function ShellAskDock({
  ask,
  data,
  abs
}: {
  ask: ShellAsk;
  data: ShellContextData | null;
  abs: (url?: string | null) => string | undefined;
}) {
  if (!ask.agent) return null;
  return (
    <AskDock
      agentId={ask.agent}
      open={ask.open}
      onClose={() => ask.setOpen(false)}
      workspaceName={data?.workspace.name}
      suggestions={ask.suggestions}
      threadsHref={abs(data?.links.threads)}
    />
  );
}
