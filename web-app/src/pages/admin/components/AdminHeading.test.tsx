// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { AdminHeadingProvider, useAdminHeading } from "./AdminHeading";

const OwnHeading = () => {
  useAdminHeading();
  return <h1>Workspace health</h1>;
};

afterEach(cleanup);

describe("AdminHeadingProvider", () => {
  it("names a page that draws no heading of its own", () => {
    render(
      <AdminHeadingProvider fallback='Custom apps'>
        <div>columns</div>
      </AdminHeadingProvider>
    );
    expect(screen.getAllByRole("heading", { level: 1 }).map((h) => h.textContent)).toEqual([
      "Custom apps"
    ]);
  });

  it("stays out of the way of a page that does, so there is one h1, not two", () => {
    render(
      <AdminHeadingProvider fallback='Workspace health'>
        <OwnHeading />
      </AdminHeadingProvider>
    );
    expect(screen.getAllByRole("heading", { level: 1 })).toHaveLength(1);
    expect(screen.queryByTestId("admin-page-heading-fallback")).toBeNull();
  });

  it("comes back when that page goes", () => {
    const { rerender } = render(
      <AdminHeadingProvider fallback='Tenants'>
        <OwnHeading />
      </AdminHeadingProvider>
    );
    rerender(
      <AdminHeadingProvider fallback='Tenants'>
        <div />
      </AdminHeadingProvider>
    );
    expect(screen.getByTestId("admin-page-heading-fallback")).toHaveTextContent("Tenants");
  });
});
