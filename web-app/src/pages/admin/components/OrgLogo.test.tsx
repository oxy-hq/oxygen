// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { OrgLogo } from "./OrgLogo";

const getLogo = vi.hoisted(() => vi.fn());
vi.mock("@/services/api/adminTenants", () => ({ AdminOrgsService: { getLogo } }));

const renderLogo = (hasLogo?: boolean) => {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={client}>
      <OrgLogo orgId='org-1' name='acme' hasLogo={hasLogo} />
    </QueryClientProvider>
  );
};

beforeEach(() => {
  getLogo.mockReset();
  getLogo.mockResolvedValue(new Blob(["<svg/>"], { type: "image/svg+xml" }));
});
afterEach(cleanup);

describe("admin OrgLogo", () => {
  it("asks for nothing when the row says the org has no logo", async () => {
    const { container } = renderLogo(false);
    expect(container.textContent).toBe("A");
    // The control below shows the request would have gone out by now.
    await Promise.resolve();
    expect(getLogo).not.toHaveBeenCalled();
    expect(container.querySelector("img")).toBeNull();
  });

  it("fetches and draws the logo when the row says there is one", async () => {
    const { container } = renderLogo(true);
    await waitFor(() => expect(container.querySelector("img")).not.toBeNull());
    expect(getLogo).toHaveBeenCalledWith("org-1");
    expect(container.querySelector("img")?.getAttribute("src")).toMatch(/^data:image\/svg\+xml/);
  });

  it("asks when the caller does not say (the editor, which has no row)", async () => {
    renderLogo();
    await waitFor(() => expect(getLogo).toHaveBeenCalledWith("org-1"));
  });
});
