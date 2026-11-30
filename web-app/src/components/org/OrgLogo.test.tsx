// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { OrgLogo, orgLogoUrl } from "./OrgLogo";

afterEach(cleanup);

const acme = { id: "org-1", name: "acme", updated_at: "2026-11-30T10:00:00+00:00" };

const mark = () => screen.getByTestId("org-logo");
const image = () => mark().querySelector("img");

describe("orgLogoUrl", () => {
  it("is keyed by the org, and busts the cache with the version", () => {
    expect(orgLogoUrl("org-1")).toMatch(/\/orgs\/org-1\/logo$/);
    // `+` and `:` must not reach the query string raw.
    expect(orgLogoUrl("org-1", acme.updated_at)).toMatch(
      /\/orgs\/org-1\/logo\?v=2026-11-30T10%3A00%3A00%2B00%3A00$/
    );
  });
});

describe("OrgLogo", () => {
  it("draws the uploaded logo, not the initial", () => {
    render(<OrgLogo org={{ ...acme, has_logo: true }} />);
    expect(image()?.getAttribute("src")).toBe(orgLogoUrl(acme.id, acme.updated_at));
    expect(mark().textContent).toBe("");
    expect(mark().dataset.logo).toBe("image");
  });

  it("asks for nothing when the org has no logo, and draws the initial", () => {
    render(<OrgLogo org={{ ...acme, has_logo: false }} />);
    expect(image()).toBeNull();
    expect(mark().textContent).toBe("A");
    expect(mark().dataset.logo).toBe("initial");
  });

  it("tries the image when the org shape does not say, and falls back if it fails", () => {
    render(<OrgLogo org={acme} />);
    const img = image();
    expect(img).not.toBeNull();
    fireEvent.error(img as HTMLImageElement);
    expect(image()).toBeNull();
    expect(mark().textContent).toBe("A");
  });

  it("tries again once a new logo is uploaded after a failed load", () => {
    const { rerender } = render(<OrgLogo org={{ ...acme, has_logo: true }} />);
    fireEvent.error(image() as HTMLImageElement);
    expect(image()).toBeNull();

    // An upload bumps `updated_at`, so the URL is a new one.
    const uploaded = { ...acme, has_logo: true, updated_at: "2026-11-30T11:00:00+00:00" };
    rerender(<OrgLogo org={uploaded} />);
    expect(image()?.getAttribute("src")).toBe(orgLogoUrl(acme.id, uploaded.updated_at));
  });

  it("draws the given fallback in place of the initial", () => {
    render(<OrgLogo org={{ ...acme, has_logo: false }} fallback={<svg data-testid='icon' />} />);
    expect(screen.getByTestId("icon")).toBeTruthy();
    expect(mark().textContent).toBe("");
  });
});
