import type { MailSearch } from "@/types/appMail";

/**
 * The query keys of an app's inbound mail. Their own module because `../queryKey.ts`
 * is past the size the code-metrics gate allows; the values sit under the
 * `customApps` prefix, so `queryKeys.customApps.all()` still invalidates them.
 */
export const mailKeys = {
  /** Everything about one app's mail, in every environment. */
  app: (id: string) => ["customApps", "mail", id] as const,
  info: (id: string, environment: string) =>
    ["customApps", "mail", id, "info", environment] as const,
  held: (id: string, environment: string) =>
    ["customApps", "mail", id, "held", environment] as const,
  counts: (id: string, environment: string) =>
    ["customApps", "mail", id, "counts", environment] as const,
  /** Every list of messages in one environment, whatever it is narrowed to. */
  lists: (id: string, environment: string) =>
    ["customApps", "mail", id, "messages", environment] as const,
  messages: (id: string, environment: string, search: MailSearch) =>
    ["customApps", "mail", id, "messages", environment, search] as const,
  message: (id: string, environment: string, mailId: string) =>
    ["customApps", "mail", id, "message", environment, mailId] as const,
  /** Outside `app`, so that a write does not ask about the sender a second time. */
  senderCheck: (id: string, environment: string, pattern: string) =>
    ["customApps", "mailSenderCheck", id, environment, pattern] as const
};
