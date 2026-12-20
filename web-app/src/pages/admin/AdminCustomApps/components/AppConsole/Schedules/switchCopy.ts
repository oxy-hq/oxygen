import type { ScheduleSwitch } from "./schedules";

export interface SwitchCopy {
  short: string;
  tone: "ok" | "muted";
  sentence: string;
}

type Unknown = Extract<ScheduleSwitch, { state: "unknown" }>;

const unknownSentence = (why: Unknown["why"], where: string, label: string): string => {
  switch (why) {
    case "forbidden":
      return `You may not read ${where}'s schedules switch.`;
    case "missing":
      return `${label} has no environment row yet, so it has no switch to read.`;
    case "loading":
      return "Reading the schedules switch…";
    default:
      return "Couldn't read the schedules switch.";
  }
};

/** What the switch note says for each state of the environment's schedules switch. */
export function switchCopy(fired: ScheduleSwitch, label: string): SwitchCopy {
  const where = label.toLowerCase();
  switch (fired.state) {
    case "always":
      return {
        short: "Schedules fire",
        tone: "ok",
        sentence:
          "Production has no schedules switch: every schedule below fires, unless it is paused."
      };
    case "on":
      return {
        short: "Switch on · schedules fire",
        tone: "ok",
        sentence: `Schedules are on in ${where}: every schedule below fires, unless it is paused, against ${where}'s data.`
      };
    case "off":
      return {
        short: "Switch off · nothing fires",
        tone: "muted",
        sentence: `Schedules are off in ${where} (the default): none below fires until staff turn the environment's switch on. Run now still runs one.`
      };
    default:
      return {
        short: fired.why === "loading" ? "Reading the switch…" : "Switch unknown",
        tone: "muted",
        sentence: unknownSentence(fired.why, where, label)
      };
  }
}
