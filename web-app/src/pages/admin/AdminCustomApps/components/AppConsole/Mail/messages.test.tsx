// @vitest-environment jsdom
import { cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { toast } from "sonner";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AppMailService } from "@/services/api/appMail";
import { addressBar, message, mockMail, page, refused, renderMail } from "./mailTestHarness";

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

const row = (id: string) => screen.findByTestId(`apps-console-mail-message-${id}`);
const click = (id: string) => fireEvent.click(screen.getByTestId(`apps-console-mail-${id}`));
const searches = () => vi.mocked(AppMailService.search).mock.calls.map((call) => call[2]);

describe("the messages", () => {
  it("lists every message with what became of it, in plain words", async () => {
    vi.mocked(AppMailService.search).mockResolvedValue(
      page([
        message(),
        message({ id: "m_2", state: "delivered", reason: null, from_name: "Ann" }),
        message({ id: "m_3", state: "rejected", reason: "held_full" }),
        message({ id: "m_4", state: "failed", reason: null }),
        message({ id: "m_5", state: "expired", reason: null, subject: "", from: null })
      ])
    );
    renderMail();
    expect((await row("m_1")).textContent).toMatch(/Invoice 42.*2HeldSender is not on the list$/);
    expect((await row("m_2")).textContent).toMatch(/^Ann.*Delivered$/);
    expect((await row("m_3")).textContent).toContain("RejectedToo much mail is already held");
    expect((await row("m_4")).textContent).toContain("FailedThe function failed");
    expect((await row("m_5")).textContent).toMatch(/^No sender\(no subject\)/);
    expect(screen.queryByTestId("apps-console-mail-messages-foot")).toBeNull();
  });

  it("narrows by state, keeps the state in the address, and says what is empty", async () => {
    renderMail("?env=staging");
    await row("m_1");
    vi.mocked(AppMailService.search).mockResolvedValue(page([]));
    click("filter-failed");
    expect((await screen.findByTestId("apps-console-mail-messages-empty")).textContent).toBe(
      "No mail failed."
    );
    expect(addressBar()).toBe("/mail?env=staging&state=failed");
    expect(searches().at(-1)).toEqual({ state: "failed", q: undefined });
    click("filter-all");
    await waitFor(() => expect(addressBar()).toBe("/mail?env=staging"));
  });

  it("opens on the state the address names, and ignores one it does not know", async () => {
    renderMail("?state=held");
    await row("m_1");
    expect(searches()).toEqual([{ state: "held", q: undefined }]);
    cleanup();
    vi.mocked(AppMailService.search).mockClear();
    renderMail("?state=anything");
    await row("m_1");
    expect(searches()).toEqual([{ state: undefined, q: undefined }]);
  });

  it("searches once the typing stops, and keeps the text out of the address", async () => {
    renderMail();
    await row("m_1");
    vi.mocked(AppMailService.search).mockResolvedValue(page([]));
    for (const value of ["bil", "billing@", "billing@vendor.test "]) {
      fireEvent.change(screen.getByTestId("apps-console-mail-search"), { target: { value } });
    }
    expect((await screen.findByTestId("apps-console-mail-messages-empty")).textContent).toBe(
      "No message matches."
    );
    expect(searches().map((search) => search.q)).toEqual([undefined, "billing@vendor.test"]);
    expect(addressBar()).toBe("/mail");
  });

  it("shows a failed read as a failure, with a way to try again", async () => {
    vi.mocked(AppMailService.search).mockRejectedValue(refused("x", "the store is down", 500));
    renderMail();
    const error = await screen.findByTestId("admin-async-error");
    expect(error.textContent).toContain("Couldn’t load the messages.");
    expect(error.textContent).toContain("the store is down");
    expect(screen.queryByTestId("apps-console-mail-messages-empty")).toBeNull();
  });
});

describe("paging", () => {
  const cursors = () => vi.mocked(AppMailService.search).mock.calls.map((call) => call[3]);

  it("loads the next page with the server's cursor and keeps the rows it had", async () => {
    vi.mocked(AppMailService.search)
      .mockResolvedValueOnce(page([message()], "c1", "2026-12-01T12:00:00Z"))
      .mockResolvedValueOnce(page([message({ id: "m_2" })]));
    renderMail();
    await row("m_1");
    expect(screen.getByTestId("apps-console-mail-messages-progress").textContent).toBe(
      "1 message, back to Dec 1, 2026"
    );
    expect(screen.getByTestId("apps-console-mail-messages-more").textContent).toBe("Load more");
    click("messages-more");
    await row("m_2");
    expect(await row("m_1")).toBeTruthy();
    expect(cursors()).toEqual([undefined, "c1"]);
    expect(screen.queryByTestId("apps-console-mail-messages-more")).toBeNull();
  });

  it("says how far it looked, never that there is nothing, while there is more to read", async () => {
    vi.mocked(AppMailService.search)
      .mockResolvedValueOnce(page([], "c1", "2026-12-03T12:00:00Z"))
      .mockResolvedValueOnce(page([]));
    renderMail("?state=failed");
    expect((await screen.findByTestId("apps-console-mail-messages-progress")).textContent).toBe(
      "Nothing yet, back to Dec 3, 2026"
    );
    expect(screen.queryByTestId("apps-console-mail-messages-empty")).toBeNull();
    expect(screen.getByTestId("apps-console-mail-messages-more").textContent).toBe("Keep looking");
    click("messages-more");
    // Looked through everything: only now is it empty.
    await screen.findByTestId("apps-console-mail-messages-empty");
    expect(cursors()).toEqual([undefined, "c1"]);
  });

  it("keeps the rows when the next page fails, and says so", async () => {
    vi.mocked(AppMailService.search)
      .mockResolvedValueOnce(page([message()], "c1"))
      .mockRejectedValueOnce(new Error("down"));
    renderMail();
    await row("m_1");
    click("messages-more");
    expect((await screen.findByTestId("apps-console-mail-messages-more-error")).textContent).toBe(
      "Couldn't load more."
    );
    expect(await row("m_1")).toBeTruthy();
    vi.mocked(AppMailService.search).mockResolvedValueOnce(page([message({ id: "m_2" })]));
    click("messages-more");
    await row("m_2");
  });
});

describe("the ticked messages", () => {
  const four = [1, 2, 3, 4].map((n) => message({ id: `m_${n}` }));

  it("offers a tick on held messages only", async () => {
    vi.mocked(AppMailService.search).mockResolvedValue(
      page([message(), message({ id: "m_2", state: "delivered", reason: null })])
    );
    renderMail();
    await row("m_2");
    expect(
      screen.getByRole("checkbox", { name: "Select 'Invoice 42' from billing@vendor.test" })
    ).toBeTruthy();
    expect(screen.queryByTestId("apps-console-mail-message-m_2-select")).toBeNull();
    expect(screen.queryByTestId("apps-console-mail-bulk")).toBeNull();
    click("select-all");
    expect(screen.getByTestId("apps-console-mail-bulk").textContent).toContain("1 selected");
  });

  it("releases them after one confirm, and reports the ones that stayed", async () => {
    vi.mocked(AppMailService.search).mockResolvedValue(page(four));
    vi.mocked(AppMailService.release).mockImplementation(async (_app, _env, id) =>
      id === "m_3"
        ? { id, outcome: "held", reason: "dmarc" }
        : { id, outcome: "delivered", run_id: "r" }
    );
    renderMail();
    await row("m_4");
    click("select-all");
    click("bulk-release");
    expect(screen.getByTestId("apps-console-mail-bulk-dialog").textContent).toContain(
      "Release 4 messages in Staging?"
    );
    expect(AppMailService.release).not.toHaveBeenCalled();
    click("bulk-dialog-confirm");
    await waitFor(() =>
      expect(toast.warning).toHaveBeenCalledWith(
        "3 released, 1 still held: sender could not be verified"
      )
    );
    expect(vi.mocked(AppMailService.release).mock.calls.map((call) => call[2])).toEqual([
      "m_1",
      "m_2",
      "m_3",
      "m_4"
    ]);
    expect(toast.success).not.toHaveBeenCalled();
    expect(toast.error).not.toHaveBeenCalled();
  });

  it("goes on past a request that failed, and says how many did", async () => {
    vi.mocked(AppMailService.search).mockResolvedValue(page(four));
    vi.mocked(AppMailService.discard).mockImplementation(async (_app, _env, id) => {
      if (id === "m_1") throw refused("not_held", "no held message m_1", 404);
    });
    renderMail();
    await row("m_4");
    click("select-all");
    click("message-m_4-select");
    click("bulk-discard");
    expect(screen.getByTestId("apps-console-mail-bulk-dialog").textContent).toContain(
      "Discard 3 messages?"
    );
    click("bulk-dialog-confirm");
    await waitFor(() =>
      expect(toast.warning).toHaveBeenCalledWith("2 discarded, 1 not discarded: no longer held")
    );
    expect(AppMailService.discard).toHaveBeenCalledTimes(3);
  });

  it("forgets them when the list changes, even to one already read", async () => {
    renderMail();
    await row("m_1");
    click("filter-held");
    await row("m_1");
    click("select-all");
    expect(screen.getByTestId("apps-console-mail-bulk")).toBeTruthy();
    click("filter-all");
    await row("m_1");
    expect(screen.queryByTestId("apps-console-mail-bulk")).toBeNull();
  });
});
