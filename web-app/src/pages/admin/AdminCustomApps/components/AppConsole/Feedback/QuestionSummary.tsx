import { StarIcon, ThumbsUpIcon } from "@phosphor-icons/react";
import { AdminTrendBars } from "@/pages/admin/components/AdminTrendBars";
import type { CustomApp } from "@/types/apps";
import { formatNps, type QuestionStats } from "./surveyStats";
import { TextAnswers } from "./TextAnswers";

const pct = (share: number) => `${Math.round(share * 100)}%`;
const answers = (n: number) => `${n.toLocaleString()} ${n === 1 ? "answer" : "answers"}`;

/** A distribution as bars: `from` is the scale's first step, `flag` marks the steps that read as bad. */
const Distribution = ({
  counts,
  from,
  flag,
  testId
}: {
  counts: number[];
  from: number;
  flag?: (step: number) => boolean;
  testId: string;
}) => (
  <AdminTrendBars
    testId={testId}
    emptyLabel='No answers.'
    points={counts.map((n, i) => ({
      day: String(from + i),
      value: n,
      detail: answers(n),
      flagged: flag?.(from + i) && n > 0
    }))}
  />
);

type Of<K extends QuestionStats["kind"]> = Extract<QuestionStats, { kind: K }>;

const NpsSummary = ({ question, testId }: { question: Of<"nps">; testId: string }) => (
  <>
    <p className='flex items-baseline gap-2'>
      <span className='text-2xl tabular-nums' data-testid={`${testId}-score`}>
        {formatNps(question.score)}
      </span>
      <span className='text-muted-foreground text-xs'>
        NPS · {question.promoters} promoters, {question.passives} passives, {question.detractors}{" "}
        detractors
      </span>
    </p>
    <Distribution
      counts={question.distribution}
      from={0}
      flag={(s) => s <= 6}
      testId={`${testId}-bars`}
    />
  </>
);

const StarsSummary = ({ question, testId }: { question: Of<"stars">; testId: string }) => (
  <>
    <p className='flex items-baseline gap-2'>
      <span
        className='flex items-center gap-1 text-2xl tabular-nums'
        data-testid={`${testId}-score`}
      >
        {question.average.toFixed(1)}
        <StarIcon className='size-4 text-muted-foreground' aria-hidden />
      </span>
      <span className='text-muted-foreground text-xs'>average of 5</span>
    </p>
    <Distribution
      counts={question.distribution}
      from={1}
      flag={(s) => s <= 2}
      testId={`${testId}-bars`}
    />
  </>
);

const ThumbsSummary = ({ question, testId }: { question: Of<"thumbs">; testId: string }) => (
  <p className='flex items-baseline gap-2'>
    <span className='flex items-center gap-1 text-2xl tabular-nums' data-testid={`${testId}-score`}>
      {pct(question.upShare)}
      <ThumbsUpIcon className='size-4 text-muted-foreground' aria-hidden />
    </span>
    <span className='text-muted-foreground text-xs'>
      {question.up.toLocaleString()} of {question.answered.toLocaleString()} thumbs up
    </span>
  </p>
);

/** Why answers are shown as given: the surveys could not be read, the answers do not fit
 *  the declared type, or no survey names the question any more. */
const valuesNote = (declared: Of<"values">["declared"]): string => {
  if (declared === null) {
    return "This app\u2019s surveys could not be read, and its answers do not show which type it is, so they are shown as given.";
  }
  if (declared) {
    return "None of its answers fit the type this app\u2019s surveys give it now, and they do not show which type they were, so they are shown as given.";
  }
  return "Not in this app\u2019s surveys now, and its answers do not show which type it was, so they are shown as given.";
};

const ValuesSummary = ({ question, testId }: { question: Of<"values">; testId: string }) => (
  <>
    <p className='text-muted-foreground text-xs' data-testid={`${testId}-unknown`}>
      {valuesNote(question.declared)}
    </p>
    <AdminTrendBars
      testId={`${testId}-bars`}
      emptyLabel='No answers.'
      points={question.counts.map(({ value, n }) => ({
        day: value,
        value: n,
        detail: answers(n)
      }))}
    />
  </>
);

const QuestionBody = ({
  app,
  question,
  testId
}: {
  app: CustomApp;
  question: QuestionStats;
  testId: string;
}) => {
  switch (question.kind) {
    case "nps":
      return <NpsSummary question={question} testId={testId} />;
    case "stars":
      return <StarsSummary question={question} testId={testId} />;
    case "thumbs":
      return <ThumbsSummary question={question} testId={testId} />;
    case "values":
      return <ValuesSummary question={question} testId={testId} />;
    default:
      return <TextAnswers app={app} answers={question.answers} />;
  }
};

/**
 * One question, summed by its type (`surveyStats`): a score and its spread for NPS and
 * stars, the thumbs-up share for thumbs, the answers themselves for text, and for answers
 * whose type cannot be told, each value as given. The question is named by its id.
 */
export const QuestionSummary = ({ app, question }: { app: CustomApp; question: QuestionStats }) => {
  const testId = `admin-app-feedback-question-${question.id}`;
  return (
    <section
      className='flex min-w-0 flex-col gap-2'
      data-testid={testId}
      data-kind={question.kind}
      data-kind-source={question.source}
    >
      <h4 className='flex items-baseline gap-2 text-xs'>
        <span className='font-medium font-mono'>{question.id}</span>
        <span className='text-muted-foreground'>{answers(question.answered)}</span>
      </h4>
      <QuestionBody app={app} question={question} testId={testId} />
    </section>
  );
};
