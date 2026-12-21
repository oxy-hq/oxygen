import { AxiosError, type AxiosResponse } from "axios";
import { describe, expect, it } from "vitest";
import { errMessage } from "./errMessage";

const failed = (status: number, data: unknown) =>
  new AxiosError(
    `Request failed with status code ${status}`,
    "ERR_BAD_RESPONSE",
    undefined,
    undefined,
    {
      status,
      data
    } as AxiosResponse
  );

describe("errMessage", () => {
  it("reads a `{ message }` envelope first, even beside an error code", () => {
    expect(errMessage(failed(409, { error: "conflict", message: "Already published." }), "x")).toBe(
      "Already published."
    );
  });

  it("reads `{ error }` when that is the server's only words", () => {
    expect(
      errMessage(
        failed(502, { error: "recordings deleted, index not cleared; delete again" }),
        "Could not delete."
      )
    ).toBe("recordings deleted, index not cleared; delete again");
  });

  it("reads a plain-string body", () => {
    expect(errMessage(failed(502, "Bad gateway from the proxy"), "x")).toBe(
      "Bad gateway from the proxy"
    );
  });

  it("falls back to axios's own words when the body says nothing it can use", () => {
    expect(errMessage(failed(500, { error: { code: 7 } }), "x")).toBe(
      "Request failed with status code 500"
    );
    expect(errMessage(failed(500, undefined), "x")).toBe("Request failed with status code 500");
  });

  it("reads any other error, and the fallback for what is not one", () => {
    expect(errMessage(new Error("offline"), "x")).toBe("offline");
    expect(errMessage("nope", "Could not save.")).toBe("Could not save.");
  });
});
