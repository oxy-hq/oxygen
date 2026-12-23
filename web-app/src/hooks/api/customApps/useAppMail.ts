import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { settleLimited } from "@/libs/utils/settleLimited";
import { AppMailService } from "@/services/api/appMail";
import type { MailAllow } from "@/types/appMail";
import { mailKeys } from "./mailKeys";

export const useAppMail = (id: string, environment: string) =>
  useQuery({
    queryKey: mailKeys.info(id, environment),
    queryFn: () => AppMailService.info(id, environment)
  });

/** The held messages; idle when `enabled` is false (the app takes no mail). */
export const useHeldMail = (id: string, environment: string, enabled = true) =>
  useQuery({
    queryKey: mailKeys.held(id, environment),
    queryFn: () => AppMailService.held(id, environment),
    enabled
  });

/**
 * Every write re-reads the app's mail when it settles: a refused or raced one too. The write
 * does not wait for that. The new rows often take away the button that was pressed, and a
 * component that is gone never runs its `mutate` callbacks: no toast, and nothing closes.
 */
function useMailMutation<TVariables, TData>(
  id: string,
  mutationFn: (variables: TVariables) => Promise<TData>
) {
  const qc = useQueryClient();
  return useMutation({
    mutationFn,
    onSettled: () => {
      void qc.invalidateQueries({ queryKey: mailKeys.app(id) });
    }
  });
}

export const useAllowSender = (id: string, environment: string) =>
  useMailMutation(id, (pattern: string) => AppMailService.allow(id, environment, pattern));

export const useRemoveSender = (id: string, environment: string) =>
  useMailMutation(id, (senderId: string) => AppMailService.removeSender(id, environment, senderId));

export const useReleaseMail = (id: string, environment: string) =>
  useMailMutation(id, ({ mailId, allow }: { mailId: string; allow?: MailAllow }) =>
    AppMailService.release(id, environment, mailId, allow)
  );

export const useDiscardMail = (id: string, environment: string) =>
  useMailMutation(id, (mailId: string) => AppMailService.discard(id, environment, mailId));

export const useSendTestMail = (id: string, environment: string) =>
  useMailMutation(id, (raw: string) => AppMailService.sendTest(id, environment, raw));

export const useRunMailAgain = (id: string, environment: string) =>
  useMailMutation(id, (mailId: string) => AppMailService.runAgain(id, environment, mailId));

/** How many held messages are released or discarded at once. */
const BULK_AT_ONCE = 4;

/** Release many held messages, each on its own: one refusal does not stop the others. */
export const useBulkReleaseMail = (id: string, environment: string) =>
  useMailMutation(id, (mailIds: string[]) =>
    settleLimited(mailIds, BULK_AT_ONCE, (mailId) =>
      AppMailService.release(id, environment, mailId)
    )
  );

export const useBulkDiscardMail = (id: string, environment: string) =>
  useMailMutation(id, (mailIds: string[]) =>
    settleLimited(mailIds, BULK_AT_ONCE, (mailId) =>
      AppMailService.discard(id, environment, mailId)
    )
  );
