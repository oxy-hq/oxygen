// The JSON schema for a pass's structured answer. Field order is the order the model writes
// in: reasoning comes before the conclusion it supports.
//
// There is ONE schema, and every pass sends it. That is a cost decision, not a modelling
// one. `outputFormat` sends the schema as a `StructuredOutput` tool, tools open the prompt,
// and a cached prefix is a prefix — so four schemas meant four prefixes, and a round paid to
// write the ~32K-token prefix (the Claude Code preset, the tool definitions and the ~19K-token
// CLAUDE.md chain `settingSources` loads) once per KIND instead of once per round. Measured on
// #4168: a lens's and a verifier's first calls each wrote ~30K tokens and read none, ~$0.15
// apiece, 58% of a $0.26 lens pass. With one schema the only thing left splitting the prefix
// is `effort`, so a round writes it twice (high, medium) rather than four times.
//
// The price is that the schema can no longer say which section a pass must fill: every
// section is optional here, because a verifier that had to return `findings` could not
// answer at all. `narrowOutput` (narrow.ts) restores that check in code, against the
// `owns` on each pass's spec, and a pass that answers in the wrong section is not ok --
// the same outcome the narrow schemas gave, one layer later.

import { CATEGORIES, SEVERITIES } from "../config.ts";

const str = (description: string) => ({ type: "string", description });

/** The two sections a pass can answer in. A pass that fills the other one answered elsewhere. */
export const ANSWER_KEYS = ["findings", "results"] as const;

/** Which section of the answer a pass must fill, and what the shared schema can no longer require of it. */
export interface PassOwns {
  readonly key: (typeof ANSWER_KEYS)[number];
  /**
   * Treat the section's absence as an empty answer, rather than a failed pass. True for the
   * finders only, and the asymmetry is deliberate: a finder with nothing to report loses
   * nothing by being read as "found nothing", while a verifier read that way would discard
   * every candidate it was given. Absence still fails when the pass answered in the other
   * section -- that is a pass answering someone else's question, not an empty one.
   */
  readonly emptyWhenAbsent?: true;
  /** Top-level keys the pass's own schema used to require. */
  readonly requires?: readonly string[];
  /**
   * Fields every item must carry. `results` is shared by the verifier and the recheck, whose
   * items differ in the first of these, so without it a recheck could answer a verifier's
   * question; the rest are what that pass's own schema used to require of each item.
   */
  readonly itemRequires?: readonly string[];
}

/** A lens: findings only. */
export const OWNS_FINDINGS: PassOwns = { key: "findings", emptyWhenAbsent: true };
/** The general pass also carries the roadmap judgement, and the `roadmap` status needs it. */
export const OWNS_GENERAL: PassOwns = {
  key: "findings",
  emptyWhenAbsent: true,
  requires: ["roadmap"]
};
/** `severity` is the verifier's regrade; without it the finder's own severity would stand. */
export const OWNS_VERIFY: PassOwns = { key: "results", itemRequires: ["verdict", "severity"] };
export const OWNS_RECHECK: PassOwns = { key: "results", itemRequires: ["status"] };

/** A defect a finder pass reports. The general pass and every lens fill this. */
const FINDINGS = {
  type: "array",
  description:
    "Findings. The general pass and the lenses fill this, ALWAYS -- send an empty array when you found nothing, never omit the key. Every other pass leaves it out.",
  items: {
    type: "object",
    additionalProperties: false,
    required: [
      "reasoning",
      "title",
      "file",
      "line",
      "category",
      "severity",
      "confidence",
      "fix",
      "rule"
    ],
    properties: {
      reasoning: str("Evidence first: the changed line, what it does, and the concrete failure."),
      title: str("One line naming the defect."),
      file: str("Path from the repository root."),
      line: { type: "integer", description: "Line in the head version of the file." },
      end_line: { type: "integer" },
      category: { type: "string", enum: CATEGORIES },
      severity: { type: "string", enum: SEVERITIES },
      confidence: { type: "number", minimum: 0, maximum: 1 },
      fix: str("The concrete change."),
      rule: str("Repo guidance this breaks (CLAUDE.md section, skill, R-* id), or empty."),
      suggestion: str(
        "Only when the whole fix is new text for head lines `line` to `end_line` (or `line` alone) of `file`: that exact text, indentation included, no code fence. Omit it otherwise."
      )
    }
  }
};

/**
 * The general pass also answers the roadmap question: does the diff change behaviour a person
 * or an agent would notice, and which roadmap line is it? The `roadmap` status reads the
 * answer when the PR carries no trailer. Only the general pass is asked for it, and
 * `GeneralOutput.roadmap` was already optional in the types, so an answer without it is
 * handled where it always was.
 */
const ROADMAP = {
  type: "object",
  additionalProperties: false,
  description: "The roadmap judgement. Only the general pass fills this.",
  required: ["reasoning", "behaviour", "line"],
  properties: {
    reasoning: str(
      "What in the diff a person or an agent would notice, named concretely; or why nothing changes for them."
    ),
    behaviour: {
      type: "string",
      enum: ["changed", "unchanged"],
      description:
        "changed: the diff adds or changes product behaviour. unchanged: a fix, refactor, test, dependency or internal tool."
    },
    line: str(
      "When changed: the id of the roadmap line it belongs on, from the list given, or `new` when none fits. Empty when unchanged."
    )
  }
};

/**
 * One judgement on a candidate the pass was handed. The verifier and the recheck share this
 * section and are told apart by `verdict` against `status`: a verifier confirms or refutes a
 * candidate, a recheck says what became of an open finding.
 */
const RESULTS = {
  type: "array",
  description:
    "Judgements on the candidates you were given. The verifier fills `verdict` and `severity`; the recheck fills `status`. Fill only the fields your instructions ask for.",
  items: {
    type: "object",
    additionalProperties: false,
    required: ["id", "reason"],
    properties: {
      id: { type: "string" },
      reason: str("What in the code settles it."),
      verdict: {
        type: "string",
        enum: ["confirmed", "rejected", "uncertain"],
        description: "The verifier only."
      },
      severity: { type: "string", enum: SEVERITIES, description: "The verifier only." },
      duplicate_of: { type: "string", description: "The verifier only." },
      suggestion_ok: {
        type: "boolean",
        description:
          "The verifier only, and only for a candidate with a `suggestion`: true when replacing exactly its lines with it fixes the problem and nothing else."
      },
      status: {
        type: "string",
        enum: ["fixed", "obsolete", "withdrawn", "open"],
        description: "The recheck only."
      }
    }
  }
};

/**
 * The one schema every pass sends, so every pass shares one cached prefix. Nothing is
 * required: see the header, and `narrowOutput` for the check that replaces it.
 */
export const PASS_SCHEMA = {
  type: "object",
  additionalProperties: false,
  required: [] as string[],
  properties: {
    findings: FINDINGS,
    not_reviewed: {
      type: "array",
      items: { type: "string" },
      description: "What you could not review. Finder passes only."
    },
    roadmap: ROADMAP,
    results: RESULTS
  }
};
