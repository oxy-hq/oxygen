// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AirhouseService } from "@/services/api";
import type { AirhouseEphemeralToken } from "@/services/api/airhouse";

vi.mock("@/services/api", () => ({ AirhouseService: { mintToken: vi.fn() } }));
vi.mock("sonner", () => ({ toast: { success: vi.fn(), error: vi.fn() } }));

import { DuckDbAccess } from "./DuckDbAccess";

const mintToken = vi.mocked(AirhouseService.mintToken);

const ATTACH =
  "INSTALL quack; LOAD quack;\nATTACH 'quack:airhouse.test:9494' AS airhouse (TYPE quack, TOKEN 'ahq1.abc');";

const minted = (quack: boolean): AirhouseEphemeralToken => ({
  host: "airhouse.test",
  port: 5445,
  dbname: "acme",
  username: "eph_1",
  password: "pw",
  role: "reader",
  expires_at: "2030-01-02T03:04:05Z",
  ...(quack
    ? { quack: { host: "airhouse.test", port: 9494, token: "ahq1.abc", attach_sql: ATTACH } }
    : {})
});

const open = () =>
  render(
    <QueryClientProvider
      client={new QueryClient({ defaultOptions: { mutations: { retry: false } } })}
    >
      <DuckDbAccess workspaceId='ws-1' />
    </QueryClientProvider>
  );

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("DuckDbAccess", () => {
  it("mints nothing until asked", () => {
    open();
    expect(mintToken).not.toHaveBeenCalled();
    expect(screen.queryByTestId("airhouse-duckdb-sql")).toBeNull();
    expect(screen.getByTestId("airhouse-duckdb-get")).toHaveTextContent("Get connection");
  });

  it("shows the statement to paste, and copies it", async () => {
    mintToken.mockResolvedValue(minted(true));
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.assign(navigator, { clipboard: { writeText } });
    open();

    fireEvent.click(screen.getByTestId("airhouse-duckdb-get"));

    await waitFor(() => expect(screen.getByTestId("airhouse-duckdb-sql").textContent).toBe(ATTACH));
    expect(mintToken).toHaveBeenCalledWith("ws-1");
    expect(screen.getByTestId("airhouse-duckdb-expires")).toHaveTextContent(
      new Date("2030-01-02T03:04:05Z").toLocaleString()
    );
    expect(screen.getByTestId("airhouse-duckdb-get")).toHaveTextContent("Refresh");

    fireEvent.click(screen.getByTestId("airhouse-duckdb-copy"));
    await waitFor(() => expect(writeText).toHaveBeenCalledWith(ATTACH));
  });

  it("says so when the credential comes without a DuckDB connection", async () => {
    mintToken.mockResolvedValue(minted(false));
    open();

    fireEvent.click(screen.getByTestId("airhouse-duckdb-get"));

    await waitFor(() =>
      expect(screen.getByTestId("airhouse-duckdb-unavailable")).toBeInTheDocument()
    );
    expect(screen.queryByTestId("airhouse-duckdb-sql")).toBeNull();
  });

  it("says so when minting fails, and lets the person try again", async () => {
    mintToken.mockRejectedValue(new Error("503"));
    open();

    fireEvent.click(screen.getByTestId("airhouse-duckdb-get"));

    await waitFor(() => expect(screen.getByTestId("airhouse-duckdb-error")).toBeInTheDocument());
    expect(screen.getByTestId("airhouse-duckdb-get")).not.toBeDisabled();
  });
});
