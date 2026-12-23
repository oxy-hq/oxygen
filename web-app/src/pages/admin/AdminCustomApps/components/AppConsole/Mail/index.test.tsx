// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { AxiosError } from "axios";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AppMailService } from "@/services/api/appMail";
import type { HeldMail, MailInfo } from "@/types/appMail";
import type { CustomApp } from "@/types/apps";

vi.mock("@/services/api/appMail", () => ({
  AppMailService: {
    info: vi.fn(),
    held: vi.fn(),
    allow: vi.fn(),
    removeSender: vi.fn(),
    release: vi.fn(),
    discard: vi.fn()
  }
}));
vi.mock("@/hooks/api/customApps/useCustomApps", () => ({
  useAdminAppOrgs: () => ({ data: [{ org_slug: "acme", org_name: "Acme Foods" }] })
}));

import { MailPage } from "./index";

const app = { id: "app-1", name: "Invoices", org_slug: "acme", slug: "invoices" } as CustomApp;

const info: MailInfo = {
  address: "staging--acme--invoices@mail.test",
  function: "receive",
  allow_from: ["*@costco.com"],
  added_senders: [{ id: "s-1", pattern: "ap@food.test", added_by: "u", added_at: "2026-12-01" }]
};

const message: HeldMail = {
  id: "m_1",
  from: "billing@vendor.test",
  from_name: null,
  subject: "Invoice 42",
  received_at: "2026-12-01T10:00:00Z",
  reason: "sender_not_allowed",
  verdicts: { spf: "pass", dkim: "pass", dmarc: "pass", spam: "pass", virus: "pass" },
  to: "staging--acme--invoices@mail.test",
  test: false,
  size: 10,
  attachment_count: 2
};

const renderPage = () =>
  render(
    <QueryClientProvider
      client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
    >
      <MailPage app={app} environment='staging' scope={{ label: "Staging", warn: true }} />
    </QueryClientProvider>
  );

beforeEach(() => {
  vi.mocked(AppMailService.info).mockResolvedValue(info);
  vi.mocked(AppMailService.held).mockResolvedValue([message]);
});

afterEach(() => {
  cleanup();
  vi.resetAllMocks();
});

describe("MailPage", () => {
  it("shows the address, who can send and what is held, for the console's environment", async () => {
    renderPage();
    expect((await screen.findByTestId("apps-console-mail-address")).textContent).toBe(info.address);
    expect(screen.getByTestId("apps-console-mail-members").textContent).toBe(
      "Members of Acme Foods"
    );
    expect(screen.getByTestId("apps-console-mail-manifest-sender").textContent).toContain(
      "*@costco.com"
    );
    expect(screen.getByTestId("apps-console-mail-sender-s-1").textContent).toContain(
      "ap@food.test"
    );
    const row = await screen.findByTestId("apps-console-mail-held-m_1");
    expect(row.textContent).toContain("Sender is not on the list");
    expect(row.textContent).toContain("Invoice 42");
    expect(row.textContent).toContain("2 files");
    expect(AppMailService.held).toHaveBeenCalledWith("app-1", "staging");
  });

  it("says so when the deployment receives no mail, and when nothing is held", async () => {
    vi.mocked(AppMailService.info).mockResolvedValue({ ...info, address: null });
    vi.mocked(AppMailService.held).mockResolvedValue([]);
    renderPage();
    expect((await screen.findByTestId("apps-console-mail-no-address")).textContent).toBe(
      "This deployment does not receive mail yet."
    );
    expect(screen.queryByTestId("apps-console-mail-copy")).toBeNull();
    expect((await screen.findByTestId("apps-console-mail-held-empty")).textContent).toContain(
      "No mail is held."
    );
  });

  it("asks before releasing, and releases only on the confirm", async () => {
    vi.mocked(AppMailService.release).mockResolvedValue({ id: "m_1", outcome: "delivered" });
    renderPage();
    fireEvent.click(await screen.findByTestId("apps-console-mail-held-m_1-release"));
    expect(AppMailService.release).not.toHaveBeenCalled();
    expect(screen.getByTestId("apps-console-mail-release-dialog").textContent).toContain(
      "Deliver 'Invoice 42' to receive in Staging?"
    );
    fireEvent.click(screen.getByTestId("apps-console-mail-release-dialog-cancel"));
    expect(AppMailService.release).not.toHaveBeenCalled();
    fireEvent.click(screen.getByTestId("apps-console-mail-held-m_1-release"));
    fireEvent.click(screen.getByTestId("apps-console-mail-release-dialog-confirm"));
    await waitFor(() =>
      expect(AppMailService.release).toHaveBeenCalledWith("app-1", "staging", "m_1", undefined)
    );
  });

  it("asks before releasing and allowing the sender, then the row leaves", async () => {
    vi.mocked(AppMailService.release).mockImplementation(async () => {
      vi.mocked(AppMailService.held).mockResolvedValue([]);
      return { id: "m_1", outcome: "delivered" };
    });
    renderPage();
    const allow = await screen.findByTestId("apps-console-mail-held-m_1-release-allow");
    expect(allow.textContent).toBe("Release and always allow billing@vendor.test");
    fireEvent.click(allow);
    expect(AppMailService.release).not.toHaveBeenCalled();
    expect(screen.getByTestId("apps-console-mail-release-dialog").textContent).toContain(
      "Deliver 'Invoice 42' and always allow billing@vendor.test in Staging?"
    );
    fireEvent.click(screen.getByTestId("apps-console-mail-release-dialog-confirm"));
    await screen.findByTestId("apps-console-mail-held-empty");
    expect(AppMailService.release).toHaveBeenCalledWith("app-1", "staging", "m_1", "sender");
  });

  it("asks before discarding", async () => {
    vi.mocked(AppMailService.discard).mockResolvedValue();
    renderPage();
    fireEvent.click(await screen.findByTestId("apps-console-mail-held-m_1-discard"));
    expect(AppMailService.discard).not.toHaveBeenCalled();
    fireEvent.click(screen.getByTestId("apps-console-mail-discard-confirm"));
    await waitFor(() =>
      expect(AppMailService.discard).toHaveBeenCalledWith("app-1", "staging", "m_1")
    );
  });

  it("shows the server's refusal under the input and keeps what was typed", async () => {
    vi.mocked(AppMailService.allow).mockRejectedValue(
      new AxiosError("Request failed", "ERR_BAD_REQUEST", undefined, undefined, {
        data: { error: "public_domain", message: "allow the exact address instead" },
        status: 422,
        statusText: "",
        headers: {},
        config: {} as never
      })
    );
    renderPage();
    const input = await screen.findByTestId("apps-console-mail-allow-input");
    fireEvent.change(input, { target: { value: "*@gmail.com" } });
    fireEvent.click(screen.getByTestId("apps-console-mail-allow"));
    const dialog = await screen.findByTestId("apps-console-mail-allow-dialog");
    expect(dialog.textContent).toContain("Allow *@gmail.com in Staging?");
    expect(AppMailService.allow).not.toHaveBeenCalled();
    fireEvent.click(screen.getByTestId("apps-console-mail-allow-dialog-confirm"));
    expect((await screen.findByTestId("apps-console-mail-allow-error")).textContent).toBe(
      "allow the exact address instead"
    );
    expect((input as HTMLInputElement).value).toBe("*@gmail.com");
    expect(AppMailService.allow).toHaveBeenCalledWith("app-1", "staging", "*@gmail.com");
  });

  it("asks before removing an added sender", async () => {
    vi.mocked(AppMailService.removeSender).mockResolvedValue();
    renderPage();
    fireEvent.click(await screen.findByTestId("apps-console-mail-sender-s-1-remove"));
    expect(AppMailService.removeSender).not.toHaveBeenCalled();
    expect(screen.getByTestId("apps-console-mail-remove-dialog").textContent).toContain(
      "Stop allowing ap@food.test?"
    );
    fireEvent.click(screen.getByTestId("apps-console-mail-remove-dialog-confirm"));
    await waitFor(() =>
      expect(AppMailService.removeSender).toHaveBeenCalledWith("app-1", "staging", "s-1")
    );
  });
});

/**
 * A dialog stays mounted while it animates out. jsdom runs no animations, so this
 * gives Radix one to wait for: the closed content then stays until it "ends".
 */
const holdClosingDialogs = () => {
  const real = window.getComputedStyle.bind(window);
  vi.spyOn(window, "getComputedStyle").mockImplementation((element, pseudo) => {
    const style = real(element, pseudo);
    if (!element.hasAttribute("data-state")) return style;
    // Read on each access: Radix keeps this object and reads it again on close.
    return new Proxy(style, {
      get: (target, key) => {
        if (key === "animationName") return `dialog-${element.getAttribute("data-state")}`;
        const value = Reflect.get(target, key, target);
        return typeof value === "function" ? value.bind(target) : value;
      }
    });
  });
};

describe("a closing confirm keeps saying what was asked", () => {
  beforeEach(holdClosingDialogs);
  afterEach(() => vi.restoreAllMocks());

  const closing = async (testId: string) => {
    const dialog = screen.getByTestId(testId);
    await waitFor(() => expect(dialog.getAttribute("data-state")).toBe("closed"));
    expect(dialog.textContent).not.toMatch(/null|undefined/);
    return dialog.textContent;
  };

  it.each(["cancel", "confirm"])("release and allow, after %s", async (button) => {
    vi.mocked(AppMailService.release).mockResolvedValue({ id: "m_1", outcome: "delivered" });
    renderPage();
    fireEvent.click(await screen.findByTestId("apps-console-mail-held-m_1-release-allow"));
    fireEvent.click(screen.getByTestId(`apps-console-mail-release-dialog-${button}`));
    const text = await closing("apps-console-mail-release-dialog");
    expect(text).toContain("Deliver 'Invoice 42' and always allow billing@vendor.test in Staging?");
    expect(text).toContain("Release and allow");
  });

  it.each(["cancel", "confirm"])("allow, after %s", async (button) => {
    vi.mocked(AppMailService.allow).mockResolvedValue([]);
    renderPage();
    const input = await screen.findByTestId("apps-console-mail-allow-input");
    fireEvent.change(input, { target: { value: "ap@vendor.test" } });
    fireEvent.click(screen.getByTestId("apps-console-mail-allow"));
    await screen.findByTestId("apps-console-mail-allow-dialog");
    fireEvent.click(screen.getByTestId(`apps-console-mail-allow-dialog-${button}`));
    expect(await closing("apps-console-mail-allow-dialog")).toContain(
      "Allow ap@vendor.test in Staging?"
    );
  });

  it.each(["cancel", "confirm"])("remove, after %s", async (button) => {
    vi.mocked(AppMailService.removeSender).mockResolvedValue();
    renderPage();
    fireEvent.click(await screen.findByTestId("apps-console-mail-sender-s-1-remove"));
    fireEvent.click(screen.getByTestId(`apps-console-mail-remove-dialog-${button}`));
    expect(await closing("apps-console-mail-remove-dialog")).toContain(
      "Stop allowing ap@food.test?"
    );
  });
});
