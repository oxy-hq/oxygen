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

/**
 * One question, summed by the type its answers show: a score and its spread for NPS
 * and stars, the thumbs-up share for thumbs, the answers themselves for text. The
 * question is named by its id; the prompt lives in `oxy-app.json`, not in the answers.
 */
export const QuestionSummary = ({ app, question }: { app: CustomApp; question: QuestionStats }) => {
  const testId = `admin-app-feedback-question-${question.id}`;
  return (
    <section className='flex min-w-0 flex-col gap-2' data-testid={testId} data-kind={question.kind}>
      <h4 className='flex items-baseline gap-2 text-xs'>
        <span className='font-medium font-mono'>{question.id}</span>
        <span className='text-muted-foreground'>{answers(question.answered)}</span>
      </h4>
      {question.kind === "nps" ? (
        <>
          <p className='flex items-baseline gap-2'>
            <span className='text-2xl tabular-nums' data-testid={`${testId}-score`}>
              {formatNps(question.score)}
            </span>
            <span className='text-muted-foreground text-xs'>
              NPS · {question.promoters} promoters, {question.passives} passives,{" "}
              {question.detractors} detractors
            </span>
          </p>
          <Distribution
            counts={question.distribution}
            from={0}
            flag={(s) => s <= 6}
            testId={`${testId}-bars`}
          />
        </>
      ) : question.kind === "stars" ? (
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
      ) : question.kind === "thumbs" ? (
        <p className='flex items-baseline gap-2'>
          <span
            className='flex items-center gap-1 text-2xl tabular-nums'
            data-testid={`${testId}-score`}
          >
            {pct(question.upShare)}
            <ThumbsUpIcon className='size-4 text-muted-foreground' aria-hidden />
          </span>
          <span className='text-muted-foreground text-xs'>
            {question.up.toLocaleString()} of {question.answered.toLocaleString()} thumbs up
          </span>
        </p>
      ) : (
        <TextAnswers app={app} answers={question.answers} />
      )}
    </section>
  );
};
