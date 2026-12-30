/**
 * What two versions of an app are told: the same made-up answers, but for what
 * a version's own code works out.
 *
 * A number that moved means something only when both versions were told the
 * same: whoever asks a question first gets it answered, and the other gets that
 * same answer. But a server function is part of the app. One whose code changed
 * is run as each version has it, on the same data; a rule that changed inside it
 * would not be seen otherwise.
 */

import { join } from "node:path";
import type { Answer, AnswerSource } from "../local-app/answers.js";
import type { LocalApp } from "../local-app/app.js";
import type { DataCall } from "../local-app/calls.js";
import { questionOf } from "../local-app/question.js";
import { declaredFunctions, functionEntry } from "../publish/manifest.js";
import type { SampleData } from "../sample-data/index.js";
import { bundled } from "../sample-data/own-functions-bundle.js";
import type { Both } from "./shapes.js";

type Data = Pick<SampleData, "answer" | "gaps" | "close">;

/** Where the made-up data comes from. */
export type SampleSource = (app: LocalApp, options: { now: number }) => Promise<Data>;

/** A question that got no good answer: a screen has nothing to show for it. */
export interface InVain {
  call: DataCall;
  answer: Answer | undefined;
  /** Whether each version asked it. */
  by: Both<boolean>;
}

export interface Answers {
  /** What each version is told. */
  sources: Both<AnswerSource>;
  asked(): Both<DataCall[]>;
  /** What one version asked and the other did not: a number made of it has nothing to be compared with. */
  askedByOne(): Both<DataCall[]>;
  inVain(): InVain[];
}

export interface Told {
  answers: Answers;
  /** The functions that have other code in the new version. */
  otherCode: string[];
  gaps(): string[];
  close(): Promise<void>;
}

/** The two versions' clocks start at one instant and are never read at the same one. */
const INSTANT = /(\d{4}-\d{2}-\d{2}T\d{2}):\d{2}(?::\d{2}(?:\.\d+)?)?(?:Z|[+-]\d{2}:?\d{2})/g;
const MILLISECONDS = /\b(1[6-9]\d{8})\d{3}\b/g;

const sameQuestion = (call: DataCall): string =>
  questionOf(call)
    .replace(INSTANT, "$1")
    .replace(MILLISECONDS, (_, seconds: string) => String(Math.floor(Number(seconds) / 3600)));

/** Of the platform itself and not of the app's data. */
const isFrame = ({ kind }: DataCall): boolean => kind === "frame" || kind === "beacon";

/** Each question is put to `source` once, and its answer kept for whoever asks it again. */
function kept(source: AnswerSource): AnswerSource {
  const answers = new Map<string, ReturnType<AnswerSource>>();
  return (call) => {
    if (isFrame(call)) return source(call);
    const answer = answers.get(sameQuestion(call)) ?? source(call);
    answers.set(sameQuestion(call), answer);
    return answer;
  };
}

const isGood = (answer: Answer | undefined): boolean =>
  answer !== undefined && answer.thrown === undefined && answer.status < 400;

/** Holds what each version asks of its source, and what it is told. */
export function heard(sources: Both<AnswerSource>): Answers {
  const asked = [new Map<string, DataCall>(), new Map<string, DataCall>()] as const;
  const vain = new Map<string, InVain>();
  const from =
    (version: 0 | 1): AnswerSource =>
    async (call) => {
      const answer = await sources[version](call);
      if (isFrame(call)) return answer;
      const question = sameQuestion(call);
      asked[version].set(question, call);
      if (!isGood(answer)) {
        const { by } = vain.get(question) ?? { by: [false, false] };
        vain.set(question, { call, answer, by: [by[0] || version === 0, by[1] || version === 1] });
      }
      return answer;
    };
  const onlyBy = (version: 0 | 1): DataCall[] => {
    const other = asked[version === 0 ? 1 : 0];
    // A function may be asked for a long list in parts, and one page was open a moment longer.
    const functions = new Set(
      [...other.values()].flatMap(({ kind, name }) => (kind === "function" ? [name] : []))
    );
    return [...asked[version]].flatMap(([question, call]) => {
      const isAsked = other.has(question) || (call.kind === "function" && functions.has(call.name));
      return isAsked ? [] : [call];
    });
  };
  return {
    sources: [from(0), from(1)],
    asked: () => [[...asked[0].values()], [...asked[1].values()]],
    askedByOne: () => [onlyBy(0), onlyBy(1)],
    inVain: () => [...vain.values()]
  };
}

/** Where a bundle came from is written at its end, and is another folder for each version. */
const SOURCE_MAP = /\n\/\/# sourceMappingURL=\S*\s*$/;

/** The code of each server function, as it would be published. */
async function codeOf(app: LocalApp): Promise<Map<string, string>> {
  const names = declaredFunctions(app.manifest);
  if (names.length === 0) return new Map();
  const made = await bundled(
    names.map((name) => ({ name, entry: functionEntry(app.manifest, name) })),
    app
  );
  made.close();
  return new Map([...made.bundles].map(([name, { code }]) => [name, code.replace(SOURCE_MAP, "")]));
}

/** Ends the name of a function that is there for its code only: nobody calls it. */
const NOT_CALLED = "--not-called";

type Declared = Record<string, Record<string, unknown>>;

/** What `app` declares of its functions, each with its source wherever it is run from. */
const functionsOf = ({ dir, manifest }: LocalApp, isCalled: boolean): Declared =>
  Object.fromEntries(
    declaredFunctions(manifest).map((name) => [
      isCalled ? name : name + NOT_CALLED,
      { ...(manifest.functions as Declared)[name], entry: join(dir, functionEntry(manifest, name)) }
    ])
  );

/**
 * One version's functions on the new version's data. Rows are made to suit the
 * code that reads them, so either version is given the code of both, in the
 * same order: then the rows are the same too.
 */
function onNewData([before, after]: Both<LocalApp>, version: 0 | 1): LocalApp {
  const { manifest } = version === 0 ? before : after;
  const functions = {
    ...functionsOf(after, version === 1),
    ...functionsOf(before, version === 0)
  };
  const { migrations } = after.manifest;
  return { ...after, manifest: { ...manifest, migrations, functions } as LocalApp["manifest"] };
}

/** Whether it was told no, as by a data model without that field. A question that merely failed is another thing. */
const isRefused = ({ kind }: DataCall, answer: Answer | undefined): boolean =>
  answer !== undefined && answer.status >= 400 && (answer.status < 500 || kind === "function");

/** The made-up data both `apps` are told from. The caller closes it. */
export async function tellBoth(
  apps: Both<LocalApp>,
  sample: SampleSource,
  now: number,
  code: typeof codeOf = codeOf
): Promise<Told> {
  const [before, after] = apps;
  const [oldCode, newCode] = [await code(before), await code(after)];
  // Those that changed, and those that only the old version has.
  const own = [...oldCode.keys()].filter((name) => oldCode.get(name) !== newCode.get(name));
  const opened: Array<Promise<Data>> = [];
  const open = (app: LocalApp): Promise<Data> => {
    const data = sample(app, { now });
    opened.push(data);
    return data;
  };
  /** Made-up data takes seconds to make: only when something is asked of it. */
  const onDemand = (app: LocalApp): AnswerSource => {
    let data: Promise<Data> | undefined;
    return async (call) => {
      data ??= open(app);
      return (await data).answer(call);
    };
  };
  const data = await open(own.length > 0 ? onNewData(apps, 1) : after);
  const shared = kept(data.answer);
  const [asItRan, asItWas] = [onDemand(onNewData(apps, 0)), onDemand(before)];
  const oldSource = kept(async (call) => {
    const isOwn = call.kind === "function" && own.includes(call.name);
    const answer = await (isOwn ? asItRan(call) : shared(call));
    // The new version's data model may no longer have what the old one asks for.
    const isModel = isOwn || call.kind === "semantic" || call.kind === "sql";
    const hasOther = before.workspace !== after.workspace;
    return isModel && hasOther && isRefused(call, answer) ? asItWas(call) : answer;
  });
  return {
    answers: heard([oldSource, shared]),
    otherCode: own.filter((name) => newCode.has(name)),
    gaps: () => data.gaps().filter((gap) => !gap.includes(NOT_CALLED)),
    close: async () => {
      for (const one of opened) await (await one).close();
    }
  };
}
