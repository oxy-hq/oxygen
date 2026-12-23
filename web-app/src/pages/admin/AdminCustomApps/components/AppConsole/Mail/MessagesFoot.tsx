import { Button } from "@/components/ui/shadcn/button";
import { countOf } from "@/pages/admin/utils";
import type { MailPageOfMessages } from "@/types/appMail";

type List = {
  data: { pages: MailPageOfMessages[] } | undefined;
  isError: boolean;
  isFetchNextPageError: boolean;
  isFetchingNextPage: boolean;
  hasNextPage: boolean;
  fetchNextPage: () => unknown;
  refetch: () => unknown;
};

/** "Nothing yet, back to Dec 3, 2026": the server stopped looking, which is not the end. */
const progress = (last: MailPageOfMessages | undefined, shown: number): string => {
  const back = last?.searched_to
    ? `, back to ${new Date(last.searched_to).toLocaleDateString("en-US", { dateStyle: "medium" })}`
    : "";
  if (shown === 0) return `Nothing yet${back}`;
  const found = last?.messages.length === 0 ? "Nothing more yet" : countOf(shown, "message");
  return `${found}${back}`;
};

const failure = (list: List): string | null => {
  if (list.isFetchNextPageError) return "Couldn't load more.";
  return list.isError ? "Couldn't refresh the messages." : null;
};

/** The foot of the list: how far back it goes, and the button that goes further. */
export const MessagesFoot = ({ list, shown }: { list: List; shown: number }) => {
  const last = list.data?.pages.at(-1);
  const failed = failure(list);
  if (!list.hasNextPage && !failed) return null;
  const more = last?.messages.length === 0 ? "Keep looking" : "Load more";
  const label = failed ? "Retry" : more;
  const next = () => (list.hasNextPage ? list.fetchNextPage() : list.refetch());
  return (
    <div
      className='flex items-center justify-between gap-3 border-border-subtle border-t pt-2 text-muted-foreground text-xs'
      data-testid='apps-console-mail-messages-foot'
    >
      {failed ? (
        <span role='alert' data-testid='apps-console-mail-messages-more-error'>
          {failed}
        </span>
      ) : (
        <span role='status' data-testid='apps-console-mail-messages-progress'>
          {progress(last, shown)}
        </span>
      )}
      <Button
        type='button'
        size='sm'
        variant='outline'
        className='h-7 text-xs'
        disabled={list.isFetchingNextPage}
        onClick={next}
        data-testid='apps-console-mail-messages-more'
      >
        {list.isFetchingNextPage ? "Looking…" : label}
      </Button>
    </div>
  );
};
