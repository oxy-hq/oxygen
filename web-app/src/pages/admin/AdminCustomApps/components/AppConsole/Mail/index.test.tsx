// @vitest-environment jsdom
import { cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AppMailService } from "@/services/api/appMail";
import { mailCounts, mailInfo, mockMail, refused, renderMail } from "./mailTestHarness";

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

const allow = async (pattern: string) => {
  const input = await screen.findByTestId("apps-console-mail-allow-input");
  fireEvent.change(input, { target: { value: pattern } });
  fireEvent.click(screen.getByTestId("apps-console-mail-allow"));
  await screen.findByTestId("apps-console-mail-allow-dialog");
  return input as HTMLInputElement;
};

describe("MailPage", () => {
  it("shows the address and who can send, for the console's environment", async () => {
    renderMail();
    expect((await screen.findByTestId("apps-console-mail-address")).textContent).toBe(
      mailInfo.address
    );
    expect(screen.getByTestId("apps-console-mail-members").textContent).toBe(
      "Members of Acme Foods"
    );
    expect(screen.getByTestId("apps-console-mail-manifest-sender").textContent).toContain(
      "*@costco.com"
    );
    expect(screen.getByTestId("apps-console-mail-sender-s-1").textContent).toContain(
      "ap@food.test"
    );
    expect(AppMailService.info).toHaveBeenCalledWith("app-1", "staging");
  });

  it("says so when the deployment receives no mail", async () => {
    vi.mocked(AppMailService.info).mockResolvedValue({ ...mailInfo, address: null });
    renderMail();
    expect((await screen.findByTestId("apps-console-mail-no-address")).textContent).toBe(
      "This deployment does not receive mail yet."
    );
    expect(screen.queryByTestId("apps-console-mail-copy")).toBeNull();
  });

  it("offers a test everywhere but in production, which refuses one", async () => {
    renderMail();
    expect(await screen.findByTestId("apps-console-mail-test")).toBeTruthy();
    cleanup();
    renderMail("", "production");
    await screen.findByTestId("apps-console-mail-address");
    expect(screen.queryByTestId("apps-console-mail-test")).toBeNull();
  });
});

describe("the counts", () => {
  const cell = (id: string) => screen.getByTestId(`apps-console-mail-counts-${id}`).textContent;

  it("leads with the last day and keeps the last 7 days under it", async () => {
    renderMail();
    await waitFor(() => expect(cell("received")).toBe("Received524h · 1,240 in 7 days"));
    expect(cell("held")).toBe("Held124h · 3 in 7 days");
    expect(cell("rejected")).toBe("Rejected024h · 4 in 7 days");
    expect(cell("failed")).toBe("Failed224h · 6 in 7 days");
  });

  it("says at least when there were too many to count", async () => {
    vi.mocked(AppMailService.counts).mockResolvedValue({ ...mailCounts, capped: true });
    renderMail();
    await waitFor(() => expect(cell("received")).toBe("Received5+24h · 1,240+ in 7 days"));
  });

  it("shows a dash, never a zero, when the count did not come", async () => {
    vi.mocked(AppMailService.counts).mockRejectedValue(new Error("down"));
    renderMail();
    await waitFor(() => expect(cell("received")).toBe("Received—Couldn't count"));
  });
});

describe("who can send", () => {
  it("shows the server's refusal under the input and keeps what was typed", async () => {
    vi.mocked(AppMailService.allow).mockRejectedValue(
      refused("public_domain", "allow the exact address instead", 422)
    );
    renderMail();
    const input = await allow("*@gmail.com");
    expect(screen.getByTestId("apps-console-mail-allow-dialog").textContent).toContain(
      "Allow *@gmail.com in Staging?"
    );
    expect(AppMailService.allow).not.toHaveBeenCalled();
    fireEvent.click(screen.getByTestId("apps-console-mail-allow-dialog-confirm"));
    expect((await screen.findByTestId("apps-console-mail-allow-error")).textContent).toBe(
      "allow the exact address instead"
    );
    expect(input.value).toBe("*@gmail.com");
    expect(AppMailService.allow).toHaveBeenCalledWith("app-1", "staging", "*@gmail.com");
  });

  it("warns about a sender anyone can pretend to be, and still lets the person go on", async () => {
    vi.mocked(AppMailService.checkSender).mockResolvedValue({
      warning: { code: "no_dmarc", message: "Anyone can send as vendor.test." }
    });
    vi.mocked(AppMailService.allow).mockResolvedValue([]);
    renderMail();
    await allow("*@vendor.test");
    expect((await screen.findByTestId("apps-console-mail-sender-warning")).textContent).toBe(
      "Anyone can send as vendor.test."
    );
    expect(AppMailService.checkSender).toHaveBeenCalledWith("app-1", "staging", "*@vendor.test");
    fireEvent.click(screen.getByTestId("apps-console-mail-allow-dialog-confirm"));
    await waitFor(() =>
      expect(AppMailService.allow).toHaveBeenCalledWith("app-1", "staging", "*@vendor.test")
    );
  });

  it("says nothing when the check itself fails, and the person can go on", async () => {
    vi.mocked(AppMailService.checkSender).mockRejectedValue(new Error("down"));
    vi.mocked(AppMailService.allow).mockResolvedValue([]);
    renderMail();
    await allow("ap@vendor.test");
    const dialog = screen.getByTestId("apps-console-mail-allow-dialog");
    await waitFor(() => expect(AppMailService.checkSender).toHaveBeenCalled());
    await waitFor(() => expect(dialog.textContent).not.toContain("Checking"));
    expect(screen.queryByRole("alert")).toBeNull();
    fireEvent.click(screen.getByTestId("apps-console-mail-allow-dialog-confirm"));
    await waitFor(() => expect(AppMailService.allow).toHaveBeenCalled());
  });

  it("asks before removing an added sender", async () => {
    vi.mocked(AppMailService.removeSender).mockResolvedValue();
    renderMail();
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
    renderMail("?message=m_1");
    fireEvent.click(await screen.findByTestId("apps-console-mail-release-allow-sender"));
    fireEvent.click(screen.getByTestId(`apps-console-mail-release-dialog-${button}`));
    const text = await closing("apps-console-mail-release-dialog");
    expect(text).toContain("Deliver 'Invoice 42' and always allow billing@vendor.test in Staging?");
    expect(text).toContain("Release and allow");
  });

  it.each(["cancel", "confirm"])("allow, after %s", async (button) => {
    vi.mocked(AppMailService.allow).mockResolvedValue([]);
    renderMail();
    await allow("ap@vendor.test");
    fireEvent.click(screen.getByTestId(`apps-console-mail-allow-dialog-${button}`));
    expect(await closing("apps-console-mail-allow-dialog")).toContain(
      "Allow ap@vendor.test in Staging?"
    );
  });

  it.each(["cancel", "confirm"])("remove, after %s", async (button) => {
    vi.mocked(AppMailService.removeSender).mockResolvedValue();
    renderMail();
    fireEvent.click(await screen.findByTestId("apps-console-mail-sender-s-1-remove"));
    fireEvent.click(screen.getByTestId(`apps-console-mail-remove-dialog-${button}`));
    expect(await closing("apps-console-mail-remove-dialog")).toContain(
      "Stop allowing ap@food.test?"
    );
  });
});
