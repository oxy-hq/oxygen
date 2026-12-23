// @vitest-environment jsdom
import { cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { toast } from "sonner";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AppMailService } from "@/services/api/appMail";
import {
  addressBar,
  detail,
  mailCounts,
  message,
  mockMail,
  page,
  renderMail,
  run
} from "./mailTestHarness";

vi.mock("@/services/api/appMail");
vi.mock("sonner", () => ({
  toast: { success: vi.fn(), info: vi.fn(), warning: vi.fn(), error: vi.fn() }
}));
vi.mock("@/hooks/api/customApps/useCustomApps", () => ({
  useAdminAppOrgs: () => ({ data: [{ org_slug: "acme", org_name: "Acme Foods" }] })
}));
vi.mock("@/hooks/api/users/useCurrentUser", () => ({
  default: () => ({ data: { email: "me@oxy.test" } })
}));

beforeEach(mockMail);
afterEach(() => {
  cleanup();
  vi.resetAllMocks();
});

const click = (id: string) => fireEvent.click(screen.getByTestId(`apps-console-mail-${id}`));

/**
 * After a write the page is read again, and what comes back takes the button that was
 * pressed off the page. Here one of those reads never ends, which is what a slow one looks
 * like: the person must be told what happened without it.
 */
const movedOn = (over: Parameters<typeof detail>[0], rest = page([])) => {
  vi.mocked(AppMailService.counts).mockReturnValue(new Promise(() => {}));
  vi.mocked(AppMailService.search).mockResolvedValue(rest);
  vi.mocked(AppMailService.message).mockResolvedValue(detail(over));
};

describe("after a write, the page says what happened without waiting to be read again", () => {
  it.each([
    ["discard", "1 discarded"],
    ["release", "1 released"]
  ])("bulk %s that empties the list", async (verb, said) => {
    vi.mocked(AppMailService.counts).mockResolvedValue(mailCounts);
    vi.mocked(AppMailService.discard).mockImplementation(async () => movedOn({}));
    vi.mocked(AppMailService.release).mockImplementation(async (_app, _env, id) => {
      movedOn({});
      return { id, outcome: "delivered" };
    });
    renderMail("?state=held");
    await screen.findByTestId("apps-console-mail-message-m_1");
    click("select-all");
    click(`bulk-${verb}`);
    click("bulk-dialog-confirm");
    await waitFor(() => expect(toast.success).toHaveBeenCalledWith(said));
    await screen.findByTestId("apps-console-mail-messages-empty");
  });

  it("release", async () => {
    vi.mocked(AppMailService.release).mockImplementation(async () => {
      movedOn({ state: "running", reason: null });
      return { id: "m_1", outcome: "delivered" };
    });
    renderMail("?message=m_1");
    await screen.findByTestId("apps-console-mail-sheet-text");
    click("release");
    click("release-dialog-confirm");
    await waitFor(() => expect(toast.success).toHaveBeenCalledWith("Released"));
  });

  it("discard, which also closes the message", async () => {
    vi.mocked(AppMailService.discard).mockImplementation(async () =>
      movedOn({ state: "discarded", reason: null, kept: false, text: null })
    );
    renderMail("?message=m_1");
    await screen.findByTestId("apps-console-mail-sheet-text");
    click("discard");
    click("discard-dialog-confirm");
    await waitFor(() => expect(addressBar()).toBe("/mail"));
    expect(toast.success).toHaveBeenCalledWith("Discarded");
  });

  it("run again, which also follows the new run", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    vi.mocked(AppMailService.message).mockResolvedValue(
      detail({ state: "failed", reason: null, runs: [run()] })
    );
    vi.mocked(AppMailService.runAgain).mockImplementation(async () => {
      const queued = run({ run_id: "r_2", status: "queued", error: null, attempt: 1 });
      movedOn({ state: "running", reason: null, runs: [queued, run()] }, page([message()]));
      return { id: "m_1", outcome: "delivered", run_id: "r_2" };
    });
    renderMail("?message=m_1");
    await screen.findByTestId("apps-console-mail-sheet-text");
    click("run-again");
    click("run-dialog-confirm");
    await waitFor(() => expect(toast.success).toHaveBeenCalledWith("Running again"));
    await screen.findByTestId("apps-console-mail-run-r_2");
    vi.mocked(AppMailService.message).mockResolvedValue(
      detail({ state: "delivered", reason: null, runs: [run({ run_id: "r_2", status: "done" })] })
    );
    await vi.advanceTimersByTimeAsync(3000);
    await waitFor(() =>
      expect(screen.getByTestId("apps-console-mail-run-r_2-status").textContent).toBe("Done")
    );
    vi.useRealTimers();
  });
});
