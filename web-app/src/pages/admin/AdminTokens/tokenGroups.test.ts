import { describe, expect, it } from "vitest";
import type { PublishToken } from "@/types/publishTokens";
import { token } from "./testTokens";
import {
  describeTokenName,
  groupRows,
  pageEntries,
  publishOwner,
  searchRows,
  type TokenEntry
} from "./tokenGroups";
import { publishesAnythingForever, publishLive, toRows } from "./tokenRows";

const NOW = Date.parse("2026-12-02T12:00:00Z");
const OIDC_PROD =
  "github-oidc:oxy-hq/pokehouse-app/.github/workflows/oxy-publish.yml@refs/heads/main env=production";
const OIDC_STAGING =
  "github-oidc:oxy-hq/pokehouse-admin/.github/workflows/oxy-publish.yml@refs/heads/main env=staging";

const publish = (over: Partial<PublishToken> = {}): PublishToken => ({
  id: "p1",
  name: "ci-publish",
  token_prefix: "oxypublish_abcd",
  created_by: "u-ada",
  created_by_email: "ada@oxy.tech",
  created_at: "2026-11-01T00:00:00Z",
  last_used_at: null,
  revoked: false,
  revoked_at: null,
  app_id: null,
  expires_at: null,
  app_ref: null,
  ...over
});

/** A token an OIDC exchange minted: no person, one app, minutes to live. */
const exchanged = (id: string, name: string, createdAt: string, over: Partial<PublishToken> = {}) =>
  publish({
    id,
    name,
    created_by: null,
    created_by_email: null,
    app_id: "app-1",
    app_ref: "pokehouse/app",
    created_at: createdAt,
    expires_at: new Date(Date.parse(createdAt) + 15 * 60_000).toISOString(),
    ...over
  });

const keys = (entries: TokenEntry[]) =>
  entries.map((e) => (e.type === "group" ? `${e.key}×${e.rows.length}` : e.key));

describe("describeTokenName", () => {
  it("leads an OIDC name with the repo and quiets the workflow, ref and environment", () => {
    expect(describeTokenName(OIDC_PROD)).toEqual({
      lead: "oxy-hq/pokehouse-app",
      tail: "oxy-publish.yml@main · production",
      issuer: "GitHub OIDC"
    });
  });

  it("tells two repos of one owner apart in the lead, where a cut name could not", () => {
    const a = describeTokenName(OIDC_PROD).lead;
    const b = describeTokenName(OIDC_STAGING).lead;
    expect(a).not.toBe(b);
  });

  it("keeps a tag ref short and copes with no environment", () => {
    expect(
      describeTokenName("github-oidc:acme/app/.github/workflows/release.yml@refs/tags/v1.2").tail
    ).toBe("release.yml@v1.2");
  });

  it("leaves a name a person chose as it is", () => {
    expect(describeTokenName("ci-publish")).toEqual({
      lead: "ci-publish",
      tail: null,
      issuer: null
    });
    expect(describeTokenName("github-oidc is great").issuer).toBeNull();
  });
});

describe("publishOwner", () => {
  it("names the minter, or the machine when no person minted it", () => {
    expect(publishOwner(publish())).toBe("ada@oxy.tech");
    expect(publishOwner(exchanged("x", OIDC_PROD, "2026-12-01T00:00:00Z"))).toBe("GitHub Actions");
    expect(publishOwner(publish({ created_by_email: null }))).toBe("Unknown user");
  });
});

describe("publish token liveness", () => {
  it("reads an expired exchange token as ended, not live", () => {
    const spent = exchanged("x", OIDC_PROD, "2026-12-01T00:00:00Z");
    expect(publishLive(spent, NOW)).toBe(false);
    const fresh = exchanged("y", OIDC_PROD, "2026-12-02T11:55:00Z");
    expect(publishLive(fresh, NOW)).toBe(true);
    const [row] = toRows({ publish: [spent] }, NOW);
    expect(row.live).toBe(false);
  });

  it("warns only for a live token that names no app and never expires", () => {
    expect(publishesAnythingForever(publish(), NOW)).toBe(true);
    expect(publishesAnythingForever(publish({ revoked: true }), NOW)).toBe(false);
    expect(publishesAnythingForever(publish({ app_id: "app-1" }), NOW)).toBe(false);
    expect(publishesAnythingForever(publish({ expires_at: "2027-01-01T00:00:00Z" }), NOW)).toBe(
      false
    );
    // A server that predates the fields says nothing either way: no warning on a guess.
    expect(
      publishesAnythingForever(publish({ app_id: undefined, expires_at: undefined }), NOW)
    ).toBe(false);
  });
});

describe("groupRows", () => {
  const rows = toRows(
    {
      publish: [
        exchanged("e1", OIDC_PROD, "2026-12-02T11:58:00Z", {
          last_used_at: "2026-12-02T11:59:00Z"
        }),
        exchanged("e2", OIDC_PROD, "2026-12-01T00:00:00Z", {
          last_used_at: "2026-12-01T00:01:00Z"
        }),
        exchanged("e3", OIDC_PROD, "2026-11-30T00:00:00Z"),
        exchanged("s1", OIDC_STAGING, "2026-11-29T00:00:00Z"),
        publish({ id: "ci", created_at: "2026-11-20T00:00:00Z" })
      ],
      standing: [token({ id: "st", created_at: "2026-11-25T00:00:00Z" })]
    },
    NOW
  );

  it("folds one workflow's tokens into one line where its newest stood", () => {
    // Live first (the group's newest member is live), newest first; the ended tail after.
    const entries = groupRows(rows);
    expect(keys(entries)).toEqual([
      `publish:${OIDC_PROD}×3`,
      "standing:st",
      "publish:ci",
      "publish:s1"
    ]);
  });

  it("counts the live members and the latest use across them", () => {
    const [group] = groupRows(rows);
    expect(group.type).toBe("group");
    if (group.type !== "group") return;
    expect(group.live).toBe(1);
    expect(group.lastUsedAt).toBe("2026-12-02T11:59:00Z");
    expect(group.name.lead).toBe("oxy-hq/pokehouse-app");
  });

  it("never groups a lone exchange token, nor tokens people named alike", () => {
    const alike = toRows(
      {
        publish: [
          publish({ id: "a", name: "ci-publish" }),
          publish({ id: "b", name: "ci-publish" })
        ]
      },
      NOW
    );
    expect(groupRows(alike).every((e) => e.type === "token")).toBe(true);
    const lone = groupRows(rows).find((e) => e.key === "publish:s1");
    expect(lone?.type).toBe("token");
  });
});

describe("searchRows", () => {
  const rows = toRows(
    {
      publish: [
        exchanged("e1", OIDC_PROD, "2026-12-01T00:00:00Z"),
        exchanged("s1", OIDC_STAGING, "2026-11-29T00:00:00Z"),
        publish({ id: "ci", name: "ci-publish", token_prefix: "oxypublish_zz9" })
      ],
      standing: [token({ id: "st" })]
    },
    NOW
  );
  const ids = (q: string) => searchRows(rows, q).map((r) => r.id);

  it("matches every word somewhere, case-insensitively", () => {
    expect(ids("POKEHOUSE production")).toEqual(["e1"]);
    expect(ids("pokehouse")).toEqual(["e1", "s1"]);
  });

  it("finds a token by its holder, prefix, kind or app", () => {
    expect(ids("ada@oxy.tech")).toEqual(expect.arrayContaining(["ci", "st"]));
    expect(ids("zz9")).toEqual(["ci"]);
    expect(ids("github actions")).toEqual(["e1", "s1"]);
    expect(ids("staff & partner")).toEqual(["st"]);
    expect(ids("pokehouse/app")).toEqual(["e1", "s1"]);
  });

  it("leaves the list whole for an empty search", () => {
    expect(searchRows(rows, "  ")).toBe(rows);
  });
});

describe("pageEntries", () => {
  const entries = Array.from(
    { length: 120 },
    (_, i): TokenEntry => ({
      type: "token",
      key: `k${i}`,
      row: toRows({ publish: [publish({ id: `p${i}` })] }, NOW)[0]
    })
  );

  it("cuts pages of the given size and states the total", () => {
    const first = pageEntries(entries, 1, 50);
    expect(first.entries.map((e) => e.key)[0]).toBe("k0");
    expect(first.entries).toHaveLength(50);
    expect(first).toMatchObject({ page: 1, pages: 3, total: 120 });
    const last = pageEntries(entries, 3, 50);
    expect(last.entries.map((e) => e.key)).toEqual(
      Array.from({ length: 20 }, (_, i) => `k${100 + i}`)
    );
  });

  it("clamps a page past either end into range", () => {
    expect(pageEntries(entries, 9, 50).page).toBe(3);
    expect(pageEntries(entries, 0, 50).page).toBe(1);
    expect(pageEntries(entries, Number.NaN, 50).page).toBe(1);
    expect(pageEntries([], 4, 50)).toMatchObject({ page: 1, pages: 1, total: 0 });
  });
});
