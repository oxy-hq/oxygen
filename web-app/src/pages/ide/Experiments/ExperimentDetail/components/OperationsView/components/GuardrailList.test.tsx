// @vitest-environment jsdom

import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { GuardrailStatus } from "@/types/experiment";
import GuardrailList from "./GuardrailList";

afterEach(cleanup);

const breached: GuardrailStatus = {
  criteria: "refund_rate anomaly",
  status: "breached",
  detail: null,
  units: [
    { unit: "bondi", status: "breached", detail: "refunds 3.1x its own band" },
    { unit: "manly", status: "ok", detail: null },
    { unit: "coogee", status: "ok", detail: null }
  ]
};

const show = (guardrails: GuardrailStatus[]) =>
  render(<GuardrailList guardrails={guardrails} design='waves' assignBy={null} />);

describe("GuardrailList", () => {
  it("prints a breach's sentence once, though the server rolls it up as the criterion's detail too", () => {
    // `roll_up` (crates/api-experiment/src/experiment/check/guardrails.rs) sets a breached
    // criterion's detail to its breached unit's detail.
    show([{ ...breached, detail: "refunds 3.1x its own band" }]);

    const text = screen.getByTestId("experiment-check-guardrail-0").textContent ?? "";
    expect(text.split("refunds 3.1x its own band")).toHaveLength(2);
    expect(screen.getByTestId("experiment-guardrail-breached-unit")).toHaveTextContent("bondi");
  });

  it("keeps a criterion's own sentence that no unit line repeats", () => {
    show([
      {
        criteria: "refund_rate anomaly",
        status: "not_checked",
        detail: "1 of 2 treated units not checked",
        units: [
          { unit: "bondi", status: "not_checked", detail: "no rows yet" },
          { unit: "manly", status: "ok", detail: null }
        ]
      }
    ]);

    expect(screen.getByTestId("experiment-check-guardrail-0")).toHaveTextContent(
      "1 of 2 treated units not checked"
    );
  });
});
