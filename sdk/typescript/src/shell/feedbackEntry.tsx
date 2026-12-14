// The shell's "Send feedback" entry. An app marks one survey `menu` in
// `insights.surveys` (oxy-app.json); the shell then offers it at the foot of the
// rail and in the phone's nav sheet, for the person to open whenever they have
// something to say. The platform's survey widget (`<base>__oxy/survey.js`) draws
// and records it; the entry only asks it to open (`window.oxySurvey.open`),
// which shows it every time, whatever its `once` and `sample` say. No menu
// survey on the page, no entry: the server injects `insights` only for a build
// that declared it.

import { readInjectedAppConfig } from "../custom-app/inject";
import type { RailItem } from "./ShellRail";

/** Phosphor's MegaphoneSimple at the regular weight: speaking up, not Oxygen's
 *  chat bubble or its send plane (the SDK carries no icon library, so its path is
 *  inlined, as Home's is). Chosen 1 Dec 2026 over a chat bubble, a smiley, a
 *  paper plane and a light bulb. */
function MegaphoneIcon() {
  return (
    <svg width='16' height='16' viewBox='0 0 256 256' fill='currentColor' aria-hidden='true'>
      <path d='M228.54,86.66l-176.06-54A16,16,0,0,0,32,48V192a16,16,0,0,0,16,16,16,16,0,0,0,4.52-.65L136,181.73V192a16,16,0,0,0,16,16h32a16,16,0,0,0,16-16v-29.9l28.54-8.75A16.09,16.09,0,0,0,240,138V102A16.09,16.09,0,0,0,228.54,86.66ZM136,165,48,192V48l88,27Zm48,27H152V176.82L184,167Zm40-54-.11,0L152,160.08V79.92l71.89,22,.11,0v36Z' />
    </svg>
  );
}

/** The survey this page offers from the menu, and the entry's name. */
export function menuSurvey(): { id: string; label: string } | undefined {
  const survey = readInjectedAppConfig()?.insights?.surveys?.find((s) => s.menu === true);
  return survey ? { id: survey.id, label: survey.title?.trim() || "Send feedback" } : undefined;
}

/** The rail's and the nav sheet's footer: "Send feedback", or nothing. */
export function feedbackEntries(): RailItem[] | undefined {
  const survey = menuSurvey();
  if (!survey) return undefined;
  return [
    {
      key: "oxy-feedback",
      label: survey.label,
      testId: "rail-feedback",
      icon: <MegaphoneIcon />,
      onSelect: () => window.oxySurvey?.open?.(survey.id)
    }
  ];
}
