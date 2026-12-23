import { AxiosError } from "axios";
import { describe, expect, it } from "vitest";
import type { MailAnswer } from "@/types/appMail";
import { bulkDiscardNote, bulkReleaseNote } from "./bulkModel";

const ok = <T>(value: T) => ({ status: "fulfilled" as const, value });
const failed = (reason: unknown) => ({ status: "rejected" as const, reason });
const refused = (error: string, message: string) =>
  new AxiosError("Request failed", "ERR_BAD_REQUEST", undefined, undefined, {
    data: { error, message },
    status: 409,
    statusText: "",
    headers: {},
    config: {} as never
  });
const answer = (outcome: MailAnswer["outcome"], reason?: string) =>
  ok<MailAnswer>({ id: "m", outcome, reason });

describe("bulkReleaseNote", () => {
  it("is good only when every message was released", () => {
    expect(bulkReleaseNote([answer("delivered"), answer("delivered")])).toEqual({
      ok: true,
      text: "2 released"
    });
  });

  it("counts each thing that went another way, the released ones first", () => {
    expect(
      bulkReleaseNote([
        answer("held", "dmarc"),
        answer("delivered"),
        failed(refused("not_held", "no held message m_4")),
        failed(refused("not_held", "no held message m_5")),
        answer("held", "dmarc"),
        answer("dropped", "virus"),
        failed(new Error("Network Error"))
      ])
    ).toEqual({
      ok: false,
      text: "1 released, 2 still held: sender could not be verified, 2 not released: no longer held, 1 dropped: has a virus, 1 not released: the request failed"
    });
  });
});

describe("bulkDiscardNote", () => {
  it("counts the ones that stayed", () => {
    expect(bulkDiscardNote([ok(undefined), failed(refused("x", "gone")), ok(undefined)])).toEqual({
      ok: false,
      text: "2 discarded, 1 not discarded: gone"
    });
  });
});
