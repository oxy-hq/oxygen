import assert from "node:assert/strict";
import { test } from "node:test";
import { narrowOutput } from "./narrow.ts";
import { OWNS_FINDINGS, OWNS_GENERAL, OWNS_RECHECK, OWNS_VERIFY } from "./schemas.ts";

test("a finder's answer passes, empty findings included", () => {
  // Empty is a real answer: the pass read the diff and found nothing.
  assert.deepEqual(narrowOutput({ findings: [], not_reviewed: [] }, OWNS_FINDINGS), {
    findings: [],
    not_reviewed: []
  });
  const one = { findings: [{ title: "x" }], not_reviewed: [] };
  assert.deepEqual(narrowOutput(one, OWNS_FINDINGS), one);
});

test("a pass that answers in another pass's section is not an answer", () => {
  // The whole point of `owns`: the shared schema accepts this, the round must not.
  assert.equal(narrowOutput({ results: [] }, OWNS_FINDINGS), null);
  assert.equal(narrowOutput({ findings: [] }, OWNS_VERIFY), null);
});

test("the verifier and the recheck are told apart by their discriminator", () => {
  const verdicts = { results: [{ id: "1", reason: "r", verdict: "confirmed", severity: "nit" }] };
  const statuses = { results: [{ id: "1", reason: "r", status: "fixed" }] };
  assert.deepEqual(narrowOutput(verdicts, OWNS_VERIFY), verdicts);
  assert.deepEqual(narrowOutput(statuses, OWNS_RECHECK), statuses);
  // Each would be the other's wrong answer, and both share the `results` key.
  assert.equal(narrowOutput(statuses, OWNS_VERIFY), null);
  assert.equal(narrowOutput(verdicts, OWNS_RECHECK), null);
});

test("one item missing its discriminator fails the pass, rather than being dropped", () => {
  // Keeping the rest would turn "answered the wrong question" into "confirmed nothing",
  // and a round that silently loses verdicts posts fewer findings than it found.
  const mixed = {
    results: [
      { id: "1", reason: "r", verdict: "confirmed", severity: "nit" },
      { id: "2", reason: "r" }
    ]
  };
  assert.equal(narrowOutput(mixed, OWNS_VERIFY), null);
});

test("a non-object and a non-array section are null", () => {
  // `{}` is absent, not malformed, and a finder reads that as "found nothing" -- below.
  for (const raw of [null, undefined, "{}", 7, [], { findings: "none" }])
    assert.equal(narrowOutput(raw, OWNS_FINDINGS), null, `${JSON.stringify(raw)}`);
});

test("without owns, any object is taken as given", () => {
  assert.deepEqual(narrowOutput({ anything: 1 }), { anything: 1 });
  assert.equal(narrowOutput([], undefined), null);
});

test("a finder that omits findings entirely found nothing, rather than failing", () => {
  // The common case on a clean PR, and the schema's own description used to invite it.
  // A null here would report a pass that ran to completion as not run.
  assert.deepEqual(narrowOutput({ not_reviewed: [] }, OWNS_FINDINGS), {
    not_reviewed: [],
    findings: []
  });
  assert.deepEqual(narrowOutput({}, OWNS_FINDINGS), { findings: [] });
});

test("an omitted section still fails when the pass answered in the other one", () => {
  // Not "found nothing" -- a finder that filled `results` answered the verifier's question.
  assert.equal(narrowOutput({ results: [] }, OWNS_FINDINGS), null);
});

test("a verifier that omits results has not verified", () => {
  // The opposite reading to a finder's: empty would discard every candidate it was given,
  // so this must fail and let the round fall back to the finders' own severities.
  assert.equal(narrowOutput({}, OWNS_VERIFY), null);
  assert.equal(narrowOutput({}, OWNS_RECHECK), null);
});

test("the general pass must carry the roadmap judgement", () => {
  // Its own schema used to require it, and the `roadmap` status has no other input.
  const withRoadmap = { findings: [], roadmap: { behaviour: "unchanged" } };
  assert.deepEqual(narrowOutput(withRoadmap, OWNS_GENERAL), withRoadmap);
  assert.equal(narrowOutput({ findings: [] }, OWNS_GENERAL), null);
  // A lens is not asked for one.
  assert.deepEqual(narrowOutput({ findings: [] }, OWNS_FINDINGS), { findings: [] });
});

test("a verified result carries the verifier's regrade, not just its verdict", () => {
  // Without `severity` the finder's own grade would silently stand.
  const graded = { results: [{ id: "1", reason: "r", verdict: "confirmed", severity: "nit" }] };
  assert.deepEqual(narrowOutput(graded, OWNS_VERIFY), graded);
  assert.equal(
    narrowOutput({ results: [{ id: "1", reason: "r", verdict: "confirmed" }] }, OWNS_VERIFY),
    null
  );
});
