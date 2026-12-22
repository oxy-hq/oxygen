import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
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

/** Every write re-reads the app's mail when it settles: a refused or raced one too. */
function useMailMutation<TVariables, TData>(
  id: string,
  mutationFn: (variables: TVariables) => Promise<TData>
) {
  const qc = useQueryClient();
  return useMutation({
    mutationFn,
    onSettled: () => qc.invalidateQueries({ queryKey: mailKeys.app(id) })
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
