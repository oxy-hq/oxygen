// @vitest-environment jsdom
import { cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AppMailService } from "@/services/api/appMail";
import { addressBar, mockMail, refused, renderMail } from "./mailTestHarness";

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

const field = (id: string) =>
  screen.getByTestId(`apps-console-mail-test-${id}`) as HTMLInputElement;
const type = (id: string, value: string) => fireEvent.change(field(id), { target: { value } });
const send = () => fireEvent.click(field("send"));
const openForm = async () => {
  renderMail();
  fireEvent.click(await screen.findByTestId("apps-console-mail-test"));
};
const sent = () => vi.mocked(AppMailService.sendTest).mock.calls[0];

describe("send a test", () => {
  it("starts from the signed-in person, sends what was typed, and says what it came to", async () => {
    vi.mocked(AppMailService.sendTest).mockResolvedValue({
      id: "m_9",
      outcome: "held",
      reason: "sender_not_allowed"
    });
    await openForm();
    expect(field("from").value).toBe("me@oxy.test");
    type("from", "stranger@else.test");
    type("subject", "Hello");
    type("message", "First line");
    send();
    expect((await screen.findByTestId("apps-console-mail-test-result")).textContent).toBe(
      "Held: sender is not on the list."
    );
    expect(sent().slice(0, 2)).toEqual(["app-1", "staging"]);
    expect(sent()[2]).toContain("From: stranger@else.test\r\n");
    expect(sent()[2]).toContain("To: staging--acme--invoices@mail.test\r\n");
    expect(sent()[2]).toContain("Subject: Hello\r\n");
    expect(sent()[2]).toContain(btoa("First line"));
    fireEvent.click(field("open"));
    await waitFor(() => expect(addressBar()).toBe("/mail?message=m_9"));
  });

  it("sends the chosen file", async () => {
    vi.mocked(AppMailService.sendTest).mockResolvedValue({ id: "m_9", outcome: "delivered" });
    await openForm();
    const file = new File(["a,b"], "rows.csv", { type: "text/csv" });
    fireEvent.change(field("file"), { target: { files: [file] } });
    send();
    expect((await screen.findByTestId("apps-console-mail-test-result")).textContent).toBe(
      "Delivered. receive is running."
    );
    expect(sent()[2]).toContain('filename="rows.csv"');
    expect(sent()[2]).toContain(btoa("a,b"));
  });

  it("sends on a page served over plain HTTP, each message under an id of its own", async () => {
    // What such a page's `crypto` lacks.
    vi.stubGlobal("crypto", { getRandomValues: crypto.getRandomValues.bind(crypto) });
    try {
      vi.mocked(AppMailService.sendTest).mockRejectedValue(refused("x", "the store is down"));
      await openForm();
      send();
      await waitFor(() => expect(AppMailService.sendTest).toHaveBeenCalledTimes(1));
      await screen.findByTestId("apps-console-mail-test-error");
      send();
      await waitFor(() => expect(AppMailService.sendTest).toHaveBeenCalledTimes(2));
      const ids = vi
        .mocked(AppMailService.sendTest)
        .mock.calls.map((call) => /Message-ID: <([0-9a-f]{32})@/.exec(String(call[2]))?.[1]);
      expect(ids[0]).toBeTruthy();
      expect(ids[1]).toBeTruthy();
      expect(ids[1]).not.toBe(ids[0]);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("asks for a sender before sending anything", async () => {
    await openForm();
    type("from", "nobody");
    send();
    expect((await screen.findByTestId("apps-console-mail-test-error")).textContent).toBe(
      "Enter an email address."
    );
    expect(AppMailService.sendTest).not.toHaveBeenCalled();
  });

  it("shows the server's refusal and keeps what was typed", async () => {
    vi.mocked(AppMailService.sendTest).mockRejectedValue(refused("x", "the store is down"));
    await openForm();
    type("subject", "Hello");
    send();
    expect((await screen.findByTestId("apps-console-mail-test-error")).textContent).toBe(
      "the store is down"
    );
    expect(field("subject").value).toBe("Hello");
  });
});
