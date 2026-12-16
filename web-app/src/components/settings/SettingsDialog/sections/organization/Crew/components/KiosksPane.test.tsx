// @vitest-environment jsdom

import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { KioskDevice, KioskDeviceRow } from "@/types/frontline";
import { KiosksPane } from "./KiosksPane";

// Which kiosk this browser is: the one input the badge reads. Everything the
// rows do (reissue, revoke, the idle editor, the new-kiosk dialog) is inert.
let thisBrowser: KioskDevice | undefined;

vi.mock("@/hooks/auth/useFrontline", () => ({
  useKioskDevice: () => ({ data: thisBrowser })
}));
// The re-enrol mutation is the one the tests below drive; it answers with a
// link through the caller's `onSuccess`, as react-query does.
const reenrolMutate = vi.hoisted(() => vi.fn());

vi.mock("@/hooks/api/organizations", () => {
  const idle = () => ({ mutate: vi.fn(), mutateAsync: vi.fn(), isPending: false });
  return {
    useReenrolDevice: () => ({ mutate: reenrolMutate, isPending: false }),
    useReissueEnrolLink: idle,
    useRevokeDevice: idle,
    useUpdateDevice: idle,
    useCreateDevice: idle,
    useLocations: () => ({ data: [] })
  };
});

afterEach(() => {
  cleanup();
  thisBrowser = undefined;
  reenrolMutate.mockReset();
});

const row = (id: string, name: string): KioskDeviceRow => ({
  id,
  name,
  return_to: null,
  created_at: "2026-09-01T00:00:00Z",
  bound_at: "2026-09-01T01:00:00Z",
  last_seen_at: null,
  revoked_at: null,
  enrol_expires_at: null,
  location_id: null,
  location_name: null,
  idle_timeout_seconds: 1800
});

const DEVICES = [row("kiosk-1", "Front counter"), row("kiosk-2", "Drive-thru")];

const pane = (devices: KioskDeviceRow[] = DEVICES) =>
  render(
    <QueryClientProvider client={new QueryClient()}>
      <KiosksPane
        orgId='org-1'
        orgSlug='poke-house'
        apps={[]}
        devices={devices}
        isPending={false}
        isError={false}
      />
    </QueryClientProvider>
  );

const bound = (id: string | undefined): KioskDevice => ({
  bound: true,
  id,
  org: "poke-house",
  orgName: "Poke House",
  device: "Front counter",
  returnTo: null
});

describe("KiosksPane — This browser", () => {
  it("marks the row whose id is this browser's kiosk, and only that row", () => {
    thisBrowser = bound("kiosk-1");
    pane();
    expect(screen.getByTestId("settings-crew-kiosk-this-browser-kiosk-1")).toHaveTextContent(
      "This browser"
    );
    expect(screen.queryByTestId("settings-crew-kiosk-this-browser-kiosk-2")).toBeNull();
    expect(screen.getAllByText("This browser")).toHaveLength(1);
  });

  it("marks nothing in a browser that is no kiosk, or one the server did not name", () => {
    thisBrowser = { bound: false };
    const { unmount } = pane();
    expect(screen.queryByText("This browser")).toBeNull();
    unmount();

    // A server older than the `id` field: no row can be matched, so none is.
    thisBrowser = bound(undefined);
    pane();
    expect(screen.queryByText("This browser")).toBeNull();
  });
});

describe("KiosksPane — Device key", () => {
  it("marks a live kiosk enrolled with its own key, and no other", () => {
    const keyed = { ...row("kiosk-1", "Front till"), key_bound_at: "2026-12-15T00:00:00Z" };
    const revoked = {
      ...row("kiosk-2", "Old till"),
      key_bound_at: "2026-12-15T00:00:00Z",
      revoked_at: "2026-12-16T00:00:00Z"
    };
    pane([keyed, revoked, row("kiosk-3", "Counter browser")]);
    expect(screen.getByTestId("settings-crew-kiosk-device-key-kiosk-1")).toHaveTextContent(
      "Device key"
    );
    expect(screen.queryByTestId("settings-crew-kiosk-device-key-kiosk-2")).toBeNull();
    expect(screen.queryByTestId("settings-crew-kiosk-device-key-kiosk-3")).toBeNull();
  });
});

describe("KiosksPane — Re-enroll", () => {
  const waiting: KioskDeviceRow = {
    ...row("kiosk-3", "Back office"),
    bound_at: null,
    enrol_expires_at: new Date(Date.now() + 60 * 60 * 1000).toISOString()
  };
  const revoked: KioskDeviceRow = {
    ...row("kiosk-4", "Old till"),
    revoked_at: "2026-09-02T00:00:00Z"
  };

  it("is offered on a bound kiosk only — a waiting one gets New link, a revoked one nothing", () => {
    pane([row("kiosk-1", "Front till"), waiting, revoked]);
    expect(screen.getByTestId("settings-crew-kiosk-reenrol-kiosk-1")).toHaveTextContent(
      "Re-enroll"
    );
    expect(screen.queryByTestId("settings-crew-kiosk-reenrol-kiosk-3")).toBeNull();
    expect(screen.getByTestId("settings-crew-kiosk-new-link-kiosk-3")).toBeTruthy();
    expect(screen.queryByTestId("settings-crew-kiosk-reenrol-kiosk-4")).toBeNull();
    expect(screen.queryByTestId("settings-crew-kiosk-new-link-kiosk-1")).toBeNull();
  });

  it("asks first, then shows the one-time link the server answered", () => {
    reenrolMutate.mockImplementation((_vars, opts) =>
      opts.onSuccess({
        id: "kiosk-1",
        name: "Front till",
        enrol_url: "https://app.example/api/frontline/devices/bind?token=fresh",
        bind_path: "/api/frontline/devices/bind?token=fresh",
        expires_at: "2026-09-02T01:00:00Z"
      })
    );
    pane([row("kiosk-1", "Front till")]);
    fireEvent.click(screen.getByTestId("settings-crew-kiosk-reenrol-kiosk-1"));
    // Nothing is issued until the admin confirms: the link takes the kiosk over.
    expect(reenrolMutate).not.toHaveBeenCalled();
    expect(screen.getByText("Re-enroll Front till?")).toBeTruthy();
    fireEvent.click(screen.getByTestId("settings-crew-reenrol-confirm"));
    expect(reenrolMutate).toHaveBeenCalledTimes(1);
    expect(reenrolMutate.mock.calls[0][0]).toEqual({ orgId: "org-1", deviceId: "kiosk-1" });
    expect(screen.getByTestId("settings-crew-enrol-link")).toHaveValue(
      "https://app.example/api/frontline/devices/bind?token=fresh"
    );
  });
});
