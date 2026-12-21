// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AppFormsService, type FormField, type FormSummary } from "@/services/api/appForms";
import type { CustomApp } from "@/types/apps";

vi.mock("@/services/api/appForms", () => ({
  AppFormsService: { forms: vi.fn(), fields: vi.fn() }
}));

import { FormsTab } from "./index";

const app = { id: "app-1", name: "Ops", org_slug: "acme", slug: "ops" } as CustomApp;

const field = (name: string, sessions: number, dropOffs: number): FormField => ({
  field: name,
  sessions,
  medianMs: 1000,
  leftBlank: 0,
  refilled: 0,
  dropOffs,
  reachedMs: 0
});

/** Production's waste entry: saved by a function call, never by a `<form>` submit. */
const wasteEntry: FormSummary = {
  path: "/",
  form: "",
  started: 1,
  submitted: 0,
  submitSignal: false
};
const temperatureLog: FormSummary = {
  path: "/temps",
  form: "temperature-log",
  started: 8,
  submitted: 6,
  submitSignal: true
};

const renderTab = () =>
  render(
    <QueryClientProvider
      client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
    >
      <FormsTab app={app} environment='production' scope={{ label: "Production" }} />
    </QueryClientProvider>
  );

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("Forms tab", () => {
  it("says a screen gave no submit signal instead of reading its entries as given up", async () => {
    vi.mocked(AppFormsService.forms).mockResolvedValue([wasteEntry, temperatureLog]);
    vi.mocked(AppFormsService.fields).mockImplementation(async (_o, _a, q) =>
      q.form === "" ? [field("Note", 1, 1)] : [field("temperature", 8, 2)]
    );
    renderTab();
    const list = await screen.findByTestId("admin-app-forms-list");
    const waste = within(list).getByTestId("admin-app-form-none");
    expect(waste).toHaveTextContent("No submit signal on this screen");
    expect(waste).not.toHaveTextContent("0%");
    expect(await screen.findByTestId("admin-app-form-no-signal")).toBeInTheDocument();
    await screen.findByTestId("admin-app-form-field-Note");
    expect(screen.queryByTestId("admin-app-form-leak")).toBeNull();

    // Positive control: a form whose screen does say when it is done keeps both.
    expect(within(list).getByTestId("admin-app-form-temperature-log")).toHaveTextContent(
      "75% finished · 6/8"
    );
    fireEvent.click(within(list).getByTestId("admin-app-form-temperature-log"));
    expect(await screen.findByTestId("admin-app-form-leak")).toHaveTextContent(
      "Most people who gave up left from temperature"
    );
    await waitFor(() => expect(screen.queryByTestId("admin-app-form-no-signal")).toBeNull());
  });

  it("reads Reached against the sessions that started the picked form", async () => {
    vi.mocked(AppFormsService.forms).mockResolvedValue([
      { ...temperatureLog, started: 10, submitted: 4 }
    ]);
    vi.mocked(AppFormsService.fields).mockResolvedValue([
      field("search", 6, 0),
      field("note", 4, 2)
    ]);
    renderTab();
    expect(await screen.findByTestId("admin-app-form-field-search")).toHaveTextContent("60%");
    expect(screen.getByTestId("admin-app-form-field-note")).toHaveTextContent("40%");
  });
});
