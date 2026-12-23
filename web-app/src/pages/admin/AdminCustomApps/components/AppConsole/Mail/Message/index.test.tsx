// @vitest-environment jsdom
import { focusManager } from "@tanstack/react-query";
import { act, cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { toast } from "sonner";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AppMailService } from "@/services/api/appMail";
import type { MailMessageDetail } from "@/types/appMail";
import {
  addressBar,
  detail,
  message,
  mockMail,
  page,
  refused,
  renderMail,
  run
} from "../mailTestHarness";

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

const open = async (over: Partial<MailMessageDetail> = {}) => {
  vi.mocked(AppMailService.message).mockResolvedValue(detail(over));
  renderMail("?message=m_1");
  await screen.findByTestId("apps-console-mail-sheet-text");
};
const text = (id: string) => screen.getByTestId(`apps-console-mail-${id}`).textContent;
const click = (id: string) => fireEvent.click(screen.getByTestId(`apps-console-mail-${id}`));
const absent = (id: string) => expect(screen.queryByTestId(`apps-console-mail-${id}`)).toBeNull();

describe("an open message", () => {
  it("opens from its row, puts itself in the address, and closes", async () => {
    renderMail("?state=held");
    fireEvent.click(await screen.findByTestId("apps-console-mail-message-m_1-open"));
    await screen.findByTestId("apps-console-mail-sheet-text");
    expect(addressBar()).toBe("/mail?state=held&message=m_1");
    expect(AppMailService.message).toHaveBeenCalledWith("app-1", "staging", "m_1");
    fireEvent.keyDown(document.activeElement ?? document.body, { key: "Escape" });
    await waitFor(() => expect(addressBar()).toBe("/mail?state=held"));
    absent("sheet");
  });

  it("says who, to whom, why and how the checks went", async () => {
    await open({
      from_name: "Vendor",
      verdicts: { spf: "pass", dkim: "gray", dmarc: "fail", spam: "pass", virus: "not_checked" }
    });
    expect(text("sheet-subject")).toBe("Invoice 42");
    expect(text("sheet-state")).toBe("Held: Sender is not on the list");
    expect(text("sheet-from")).toBe("Vendor <billing@vendor.test>");
    expect(text("sheet-to")).toBe("staging--acme--invoices@mail.test");
    expect(text("sheet-check-dmarc")).toBe("Sender not passed");
    expect(text("sheet-check-spf")).toBe("SPF passed");
    expect(text("sheet-check-dkim")).toBe("DKIM not passed");
    expect(text("sheet-check-virus")).toBe("Virus not checked");
  });

  it("shows HTML and links in the text as the characters they are", async () => {
    const hostile =
      '<img src="https://t.test/p.png" onerror="alert(1)"><script>x()</script>\n<a href="https://evil.test">Pay</a> https://evil.test';
    await open({ text: hostile });
    const body = screen.getByTestId("apps-console-mail-sheet-body");
    expect(body.textContent).toBe(hostile);
    expect(body.childElementCount).toBe(0);
    const sheet = screen.getByTestId("apps-console-mail-sheet");
    expect(sheet.querySelector("img, script, iframe, a")).toBeNull();
  });

  it("says why there is no text", async () => {
    await open({ state: "rejected", reason: "virus", kept: false, text: null });
    expect(text("sheet-no-text")).toBe("Not kept.");
    cleanup();
    await open({ state: "expired", reason: null, kept: false, text: null });
    expect(text("sheet-no-text")).toBe("The message is no longer kept.");
    cleanup();
    await open({ text: null });
    expect(text("sheet-no-text")).toBe("This message has no text.");
    absent("sheet-text-cut");
  });

  it("says when only the start of the text is shown", async () => {
    await open({ text_cut: true });
    expect(text("sheet-text-cut")).toBe("Only the start is shown.");
  });

  it("says so when it cannot be read", async () => {
    vi.mocked(AppMailService.message).mockRejectedValue(
      refused("unknown_message", "no message m_1", 404)
    );
    renderMail("?message=m_1");
    const error = await screen.findByTestId("admin-async-error");
    expect(error.textContent).toContain("Couldn’t load the message.");
    expect(error.textContent).toContain("There is no such message.");
    expect(text("sheet-state")).toBe("Not opened");
    expect(AppMailService.message).toHaveBeenCalledTimes(1);
  });

  it("is read once: coming back to the window does not read it again", async () => {
    await open();
    act(() => focusManager.setFocused(false));
    act(() => focusManager.setFocused(true));
    // The list does refresh, which is how we know the page noticed.
    await waitFor(() =>
      expect(vi.mocked(AppMailService.search).mock.calls.length).toBeGreaterThan(1)
    );
    expect(AppMailService.message).toHaveBeenCalledTimes(1);
    act(() => focusManager.setFocused(undefined));
  });
});

describe("its files", () => {
  const files = [
    { n: 1, name: "invoice.html", content_type: "text/html", size: 2048, blocked: null },
    { n: 2, name: "setup.exe", content_type: "x/y", size: 10, blocked: "blocked_type" }
  ];

  it("offers no download for a blocked file, and says why", async () => {
    await open({ attachments: files });
    expect(text("file-1")).toContain("2.0 KiB");
    expect(screen.getByTestId("apps-console-mail-file-1-download")).toBeTruthy();
    expect(text("file-2-blocked")).toBe("Not given to the app: it is a program");
    absent("file-2-download");
  });

  it("saves a file as bytes under its name, never opening it", async () => {
    const blobs: Blob[] = [];
    vi.stubGlobal("URL", {
      createObjectURL: (blob: Blob) => {
        blobs.push(blob);
        return "blob:saved";
      },
      revokeObjectURL: () => {}
    });
    const saved: { href: string; name: string; target: string }[] = [];
    vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(function (
      this: HTMLAnchorElement
    ) {
      saved.push({ href: this.href, name: this.download, target: this.target });
    });
    vi.mocked(AppMailService.attachment).mockResolvedValue(
      new Blob(["<script>"], { type: "text/html" })
    );
    await open({ attachments: files });
    click("file-1-download");
    await waitFor(() =>
      expect(saved).toEqual([{ href: "blob:saved", name: "invoice.html", target: "" }])
    );
    expect(blobs[0].type).toBe("application/octet-stream");
    expect(AppMailService.attachment).toHaveBeenCalledWith("app-1", "staging", "m_1", 1);
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });
});

describe("a refused download", () => {
  it.each([
    [403, "This file is blocked."],
    [404, "The message was not found."],
    [409, "The message is no longer kept."],
    [500, "Couldn't download the file."]
  ])("says why in plain words (%i)", async (status, said) => {
    vi.mocked(AppMailService.attachment).mockRejectedValue(refused("code", "raw_code", status));
    await open({
      attachments: [{ n: 1, name: "a.pdf", content_type: "x/y", size: 1, blocked: null }]
    });
    click("file-1-download");
    await waitFor(() => expect(toast.error).toHaveBeenCalledWith(said));
  });
});

describe("a held message", () => {
  it("is released only on the confirm, and leaves the held list", async () => {
    vi.mocked(AppMailService.release).mockImplementation(async () => {
      vi.mocked(AppMailService.search).mockResolvedValue(page([]));
      vi.mocked(AppMailService.message).mockResolvedValue(
        detail({ state: "running", reason: null })
      );
      return { id: "m_1", outcome: "delivered" };
    });
    await open();
    absent("run-again");
    click("release");
    expect(text("release-dialog")).toContain("Deliver 'Invoice 42' to receive in Staging?");
    click("release-dialog-cancel");
    expect(AppMailService.release).not.toHaveBeenCalled();
    click("release");
    click("release-dialog-confirm");
    await screen.findByTestId("apps-console-mail-messages-empty");
    expect(AppMailService.release).toHaveBeenCalledWith("app-1", "staging", "m_1", undefined);
    expect(AppMailService.checkSender).not.toHaveBeenCalled();
    expect(text("sheet-state")).toBe("Running");
    absent("release");
  });

  it.each([
    ["sender", "billing@vendor.test", "billing@vendor.test"],
    ["domain", "everyone at vendor.test", "*@vendor.test"]
  ] as const)(
    "can also allow the %s, with a warning that stops nobody",
    async (allow, who, pattern) => {
      vi.mocked(AppMailService.checkSender).mockResolvedValue({
        warning: { code: "no_dmarc", message: "Anyone can send as vendor.test." }
      });
      vi.mocked(AppMailService.release).mockResolvedValue({ id: "m_1", outcome: "delivered" });
      await open();
      expect(text(`release-allow-${allow}`)).toBe(`Release and always allow ${who}`);
      click(`release-allow-${allow}`);
      expect((await screen.findByTestId("apps-console-mail-sender-warning")).textContent).toBe(
        "Anyone can send as vendor.test."
      );
      expect(AppMailService.checkSender).toHaveBeenCalledWith("app-1", "staging", pattern);
      click("release-dialog-confirm");
      await waitFor(() =>
        expect(AppMailService.release).toHaveBeenCalledWith("app-1", "staging", "m_1", allow)
      );
    }
  );

  it("without a sender can be released, but allows nobody", async () => {
    await open({ from: null });
    expect(screen.getByTestId("apps-console-mail-release")).toBeTruthy();
    absent("release-allow-sender");
    absent("release-allow-domain");
  });

  it("is discarded after a confirm, and closes", async () => {
    vi.mocked(AppMailService.discard).mockResolvedValue();
    await open();
    click("discard");
    expect(AppMailService.discard).not.toHaveBeenCalled();
    click("discard-dialog-confirm");
    await waitFor(() => expect(addressBar()).toBe("/mail"));
    expect(AppMailService.discard).toHaveBeenCalledWith("app-1", "staging", "m_1");
  });

  it("says why when a release is refused, and stays open", async () => {
    vi.mocked(AppMailService.release).mockRejectedValue(refused("not_held", "no held message m_1"));
    await open();
    click("release");
    click("release-dialog-confirm");
    await waitFor(() => expect(toast.error).toHaveBeenCalledWith("No longer held."));
    expect(addressBar()).toBe("/mail?message=m_1");
  });
});

describe("what the function did", () => {
  it("shows each run with its error in full", async () => {
    await open({
      state: "failed",
      reason: null,
      runs: [run(), run({ run_id: "r_0", status: "timed_out", error: null, attempts: 1 })]
    });
    expect(text("run-r_1-status")).toBe("Failed");
    expect(text("run-r_1")).toContain("try 3 of 3");
    expect(text("run-r_1-error")).toBe("TypeError: no total\n    at receive (receive.js:4)");
    expect(text("run-r_0-status")).toBe("Timed out");
    expect(text("run-r_0")).not.toContain("try");
  });

  it("says when a run is waiting to be tried again", async () => {
    await open({ state: "running", reason: null, runs: [run({ status: "queued", attempt: 2 })] });
    expect(text("run-r_1-status")).toBe("Failed, waiting to try again");
    expect(text("run-r_1")).toContain("try 2 of 3");
    expect(text("run-r_1")).toContain("The try before said:");
  });
});

describe("run again", () => {
  it.each(["held", "delivered", "running", "rejected", "discarded", "expired"] as const)(
    "is not offered on a %s message",
    async (state) => {
      await open({ state, reason: null, runs: [run({ status: "done", error: null })] });
      absent("run-again");
    }
  );

  it("is not offered when the message is no longer kept", async () => {
    await open({ state: "failed", kept: false, text: null, runs: [run()] });
    absent("run-again");
  });

  it("runs on the confirm, which names the function, then follows the new run to its end", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const failed = { state: "failed", reason: null } as const;
    vi.mocked(AppMailService.runAgain).mockImplementation(async () => {
      const queued = run({ run_id: "r_2", status: "queued", error: null, attempt: 1 });
      vi.mocked(AppMailService.message).mockResolvedValue(
        detail({ state: "running", reason: null, runs: [queued, run()] })
      );
      return { id: "m_1", outcome: "delivered", run_id: "r_2" };
    });
    vi.mocked(AppMailService.search).mockResolvedValue(page([message(failed)]));
    await open({ ...failed, runs: [run()] });
    click("run-again");
    expect(text("run-dialog")).toContain("Run receive again?");
    expect(AppMailService.runAgain).not.toHaveBeenCalled();
    click("run-dialog-confirm");
    await waitFor(() => expect(text("run-r_2-status")).toBe("Waiting to run"));
    expect(AppMailService.runAgain).toHaveBeenCalledWith("app-1", "staging", "m_1");
    absent("run-again");

    const done = run({ run_id: "r_2", status: "done", error: null, attempt: 1 });
    vi.mocked(AppMailService.message).mockResolvedValue(
      detail({ state: "delivered", reason: null, runs: [done, run()] })
    );
    vi.mocked(AppMailService.search).mockResolvedValue(
      page([message({ state: "delivered", reason: null })])
    );
    await vi.advanceTimersByTimeAsync(3000);
    await waitFor(() => expect(text("run-r_2-status")).toBe("Done"));
    await waitFor(() => expect(text("message-m_1")).toContain("Delivered"));
    // Over: nothing reads the message any more.
    const reads = vi.mocked(AppMailService.message).mock.calls.length;
    await vi.advanceTimersByTimeAsync(9000);
    expect(AppMailService.message).toHaveBeenCalledTimes(reads);
    vi.useRealTimers();
  });

  it("says the app is paused when it did not run, and follows nothing", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    vi.mocked(AppMailService.runAgain).mockResolvedValue({ id: "m_1", outcome: "paused" });
    await open({ state: "failed", reason: null, runs: [run()] });
    click("run-again");
    click("run-dialog-confirm");
    await waitFor(() =>
      expect(toast.info).toHaveBeenCalledWith("Not delivered: the app is paused.")
    );
    expect(toast.success).not.toHaveBeenCalled();
    const reads = vi.mocked(AppMailService.message).mock.calls.length;
    await vi.advanceTimersByTimeAsync(9000);
    expect(AppMailService.message).toHaveBeenCalledTimes(reads);
    vi.useRealTimers();
  });
});

describe("a run that goes on", () => {
  const running = { state: "running", reason: null } as const;
  const ended = () => {
    vi.mocked(AppMailService.message).mockResolvedValue(
      detail({ state: "delivered", reason: null, runs: [run({ status: "done", error: null })] })
    );
    vi.mocked(AppMailService.search).mockResolvedValue(
      page([message({ state: "delivered", reason: null })])
    );
  };
  const reads = () => vi.mocked(AppMailService.message).mock.calls.length;
  beforeEach(() => void vi.useFakeTimers({ shouldAdvanceTime: true }));
  afterEach(() => void vi.useRealTimers());

  it("is followed to its end after a release, with the list behind it", async () => {
    vi.mocked(AppMailService.release).mockImplementation(async () => {
      const queued = run({ status: "queued", error: null, attempt: 1 });
      vi.mocked(AppMailService.message).mockResolvedValue(detail({ ...running, runs: [queued] }));
      vi.mocked(AppMailService.search).mockResolvedValue(page([message(running)]));
      return { id: "m_1", outcome: "delivered" };
    });
    await open();
    click("release");
    click("release-dialog-confirm");
    await waitFor(() => expect(text("run-r_1-status")).toBe("Waiting to run"));
    ended();
    await vi.advanceTimersByTimeAsync(3000);
    await waitFor(() => expect(text("sheet-state")).toBe("Delivered"));
    expect(text("run-r_1-status")).toBe("Done");
    await waitFor(() => expect(text("message-m_1")).toContain("Delivered"));
  });

  it("is followed when the message is opened in the middle of it", async () => {
    await open({ ...running, runs: [run({ status: "running" })] });
    ended();
    await vi.advanceTimersByTimeAsync(3000);
    await waitFor(() => expect(text("sheet-state")).toBe("Delivered"));
    const over = reads();
    await vi.advanceTimersByTimeAsync(60_000);
    expect(reads()).toBe(over);
  });

  it("is asked about less once it is a long one, and no more when the message is closed", async () => {
    await open({ ...running, runs: [run({ status: "running" })] });
    await vi.advanceTimersByTimeAsync(27_000);
    const quick = reads();
    expect(quick).toBeGreaterThanOrEqual(9);
    await vi.advanceTimersByTimeAsync(60_000);
    expect(reads() - quick).toBeGreaterThanOrEqual(3);
    expect(reads() - quick).toBeLessThanOrEqual(5);
    fireEvent.keyDown(screen.getByTestId("apps-console-mail-sheet"), { key: "Escape" });
    await waitFor(() => absent("sheet"));
    const closed = reads();
    await vi.advanceTimersByTimeAsync(60_000);
    expect(reads()).toBe(closed);
  });
});
