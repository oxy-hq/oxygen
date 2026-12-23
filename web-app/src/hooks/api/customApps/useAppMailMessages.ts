import { useInfiniteQuery, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef } from "react";
import { handleDownloadFile } from "@/libs/utils/string";
import { AppMailService } from "@/services/api/appMail";
import type { MailAttachment, MailMessageDetail, MailSearch } from "@/types/appMail";
import { mailKeys } from "./mailKeys";

/**
 * How often an open message is read again while its run goes on: a run is usually over in
 * seconds, and each read is a row in the audit log, so a long one is asked about less.
 */
const RUN_POLL_MS = 3000;
const LONG_RUN_POLL_MS = 15_000;
const QUICK_READS = 10;

export const useMailCounts = (id: string, environment: string) =>
  useQuery({
    queryKey: mailKeys.counts(id, environment),
    queryFn: () => AppMailService.counts(id, environment)
  });

/**
 * Every message, newest first. Not `useAdminList`: its pages come from a `Link` header on
 * a GET, and here an address may be searched for, so the search is a body and `next` too.
 */
export const useMailMessages = (id: string, environment: string, search: MailSearch) =>
  useInfiniteQuery({
    queryKey: mailKeys.messages(id, environment, search),
    queryFn: ({ pageParam }) =>
      AppMailService.search(id, environment, search, pageParam ?? undefined),
    initialPageParam: null as string | null,
    getNextPageParam: (last) => last.next ?? undefined
  });

const runGoesOn = (message: MailMessageDetail | undefined): boolean =>
  ["queued", "running"].includes(message?.runs[0]?.status ?? "");

/**
 * One message in full. The server records each read, so it is read once per opening: no
 * retry, nothing on focus or reconnect, and no copy of the mail kept once it is closed.
 * Only while its newest run goes on, whoever started it, is it read again.
 */
export const useMailMessage = (id: string, environment: string, mailId: string) => {
  const qc = useQueryClient();
  const query = useQuery({
    queryKey: mailKeys.message(id, environment, mailId),
    queryFn: () => AppMailService.message(id, environment, mailId),
    staleTime: Number.POSITIVE_INFINITY,
    gcTime: 0,
    retry: false,
    refetchOnWindowFocus: false,
    refetchOnReconnect: false,
    refetchInterval: ({ state }) => {
      if (!runGoesOn(state.data)) return false;
      return state.dataUpdateCount < QUICK_READS ? RUN_POLL_MS : LONG_RUN_POLL_MS;
    }
  });

  // The list behind the message, once the run it showed is over.
  const goesOn = runGoesOn(query.data);
  const wentOn = useRef(false);
  useEffect(() => {
    const over = wentOn.current && !goesOn;
    wentOn.current = goesOn;
    if (!over) return;
    void qc.invalidateQueries({ queryKey: mailKeys.lists(id, environment) });
    void qc.invalidateQueries({ queryKey: mailKeys.counts(id, environment) });
  }, [goesOn, qc, id, environment]);
  return query;
};

/** Save one attachment. Typed as plain bytes, so no browser opens it instead. */
export const useDownloadMailAttachment = (id: string, environment: string, mailId: string) =>
  useMutation({
    mutationFn: async ({ n, name }: Pick<MailAttachment, "n" | "name">) => {
      const bytes = await AppMailService.attachment(id, environment, mailId, n);
      handleDownloadFile(new Blob([bytes], { type: "application/octet-stream" }), name);
    }
  });

/** What to know before allowing `pattern`; idle while it is `null`. A failure says nothing. */
export const useSenderCheck = (id: string, environment: string, pattern: string | null) =>
  useQuery({
    queryKey: mailKeys.senderCheck(id, environment, pattern ?? ""),
    queryFn: () => AppMailService.checkSender(id, environment, pattern ?? ""),
    enabled: pattern !== null,
    retry: false,
    staleTime: 60_000,
    refetchOnWindowFocus: false
  });
