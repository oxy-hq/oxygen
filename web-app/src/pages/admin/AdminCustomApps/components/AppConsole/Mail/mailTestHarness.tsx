import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen } from "@testing-library/react";
import { AxiosError } from "axios";
import { MemoryRouter, useLocation } from "react-router-dom";
import { vi } from "vitest";
import { AppMailService } from "@/services/api/appMail";
import type {
  MailCounts,
  MailInfo,
  MailMessage,
  MailMessageDetail,
  MailRun,
  MailVerdicts
} from "@/types/appMail";
import type { CustomApp } from "@/types/apps";
import { MailPage } from "./index";

/**
 * What the Mail page's tests share. Each test file mocks `@/services/api/appMail` itself
 * (`vi.mock` is hoisted per file); this fills the mock and renders the page on a router
 * whose address the test can read.
 */
const app = { id: "app-1", name: "Invoices", org_slug: "acme", slug: "invoices" } as CustomApp;

export const mailInfo: MailInfo = {
  address: "staging--acme--invoices@mail.test",
  function: "receive",
  allow_from: ["*@costco.com"],
  added_senders: [{ id: "s-1", pattern: "ap@food.test", added_by: "u", added_at: "2026-12-01" }]
};

export const mailCounts: MailCounts = {
  day: { received: 5, held: 1, rejected: 0, failed: 2 },
  week: { received: 1240, held: 3, rejected: 4, failed: 6 },
  capped: false
};

/** `m_1` from `billing@vendor.test`, held because the sender is not on the list. */
export const message = (over: Partial<MailMessage> = {}): MailMessage => ({
  id: "m_1",
  from: "billing@vendor.test",
  from_name: null,
  subject: "Invoice 42",
  received_at: "2026-12-01T10:00:00Z",
  state: "held",
  reason: "sender_not_allowed",
  test: false,
  size: 10,
  attachment_count: 2,
  run_id: null,
  ...over
});

const passed: MailVerdicts = {
  spf: "pass",
  dkim: "pass",
  dmarc: "pass",
  spam: "pass",
  virus: "pass"
};

export const detail = (over: Partial<MailMessageDetail> = {}): MailMessageDetail => ({
  ...message(),
  to: "staging--acme--invoices@mail.test",
  verdicts: passed,
  function: "receive",
  kept: true,
  text: "Please find the invoice attached.",
  text_cut: false,
  attachments: [],
  runs: [],
  ...over
});

export const run = (over: Partial<MailRun> = {}): MailRun => ({
  run_id: "r_1",
  status: "failed",
  error: "TypeError: no total\n    at receive (receive.js:4)",
  started_at: "2026-12-01T10:00:05Z",
  attempt: 3,
  attempts: 3,
  ...over
});

/** One page of the list, the last one unless `next` says otherwise. */
export const page = (
  messages: MailMessage[],
  next: string | null = null,
  searched_to: string | null = null
) => ({ messages, next, searched_to });

export const mockMail = () => {
  vi.mocked(AppMailService.info).mockResolvedValue(mailInfo);
  vi.mocked(AppMailService.counts).mockResolvedValue(mailCounts);
  vi.mocked(AppMailService.search).mockResolvedValue(page([message()]));
  vi.mocked(AppMailService.message).mockResolvedValue(detail());
  vi.mocked(AppMailService.checkSender).mockResolvedValue({ warning: null });
};

/** A refusal as the mail routes answer it. */
export const refused = (error: string, text: string, status = 409) =>
  new AxiosError("Request failed", "ERR_BAD_REQUEST", undefined, undefined, {
    data: { error, message: text },
    status,
    statusText: "",
    headers: {},
    config: {} as never
  });

const Address = () => {
  const { pathname, search } = useLocation();
  return <output data-testid='address-bar'>{`${pathname}${search}`}</output>;
};
export const addressBar = () => screen.getByTestId("address-bar").textContent;

export const renderMail = (search = "", environment = "staging") =>
  render(
    <QueryClientProvider
      client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
    >
      <MemoryRouter initialEntries={[`/mail${search}`]}>
        <MailPage app={app} environment={environment} scope={{ label: "Staging", warn: true }} />
        <Address />
      </MemoryRouter>
    </QueryClientProvider>
  );
