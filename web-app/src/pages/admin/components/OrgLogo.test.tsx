// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { OrgLogo } from "./OrgLogo";

const getLogo = vi.hoisted(() => vi.fn());
vi.mock("@/services/api/adminTenants", () => ({ AdminOrgsService: { getLogo } }));

const renderLogo = () => {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={client}>
      <OrgLogo orgId='org-1' name='acme' />
    </QueryClientProvider>
  );
};

beforeEach(() => {
  getLogo.mockReset();
  getLogo.mockResolvedValue(new Blob(["<svg/>"], { type: "image/svg+xml" }));
});
afterEach(cleanup);

describe("admin OrgLogo", () => {
  it("fetches and draws the logo", async () => {
    const { container } = renderLogo();
    await waitFor(() => expect(container.querySelector("img")).not.toBeNull());
    expect(getLogo).toHaveBeenCalledWith("org-1");
    expect(container.querySelector("img")?.getAttribute("src")).toMatch(/^data:image\/svg\+xml/);
  });

  it("falls back to the name's initial when the org has no logo", async () => {
    getLogo.mockResolvedValue(null);
    const { container } = renderLogo();
    await waitFor(() => expect(getLogo).toHaveBeenCalledWith("org-1"));
    expect(container.textContent).toBe("A");
    expect(container.querySelector("img")).toBeNull();
  });
});
