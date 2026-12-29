/** The local stand-in for the platform: what a page is given, and what it is refused. */

import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { request } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { type ServedBuild, serveBuild } from "./serve-build.js";

let dir: string;
let served: ServedBuild;

beforeAll(async () => {
  dir = mkdtempSync(join(tmpdir(), "oxyc-serve-"));
  mkdirSync(join(dir, "out/assets"), { recursive: true });
  writeFileSync(join(dir, "secret.txt"), "not the build's");
  writeFileSync(join(dir, "out/index.html"), "<html><head></head><body>root</body></html>");
  writeFileSync(join(dir, "out/help.html"), "<html><head></head><body>help</body></html>");
  writeFileSync(join(dir, "out/assets/app.js"), "run()");
  served = await serveBuild(`${join(dir, "out")}/`, "acme/store");
});
afterAll(async () => {
  await served.close();
  rmSync(dir, { recursive: true, force: true });
});

/** As the path is written: `fetch` would fold a `..` away before it is sent. */
function get(
  path: string,
  host?: string
): Promise<{ status?: number; type?: string; body: string }> {
  return new Promise((resolve, reject) => {
    const { hostname, port } = new URL(served.origin);
    request({ hostname: host ?? hostname, port, path }, (response) => {
      let body = "";
      response.on("data", (chunk) => {
        body += chunk;
      });
      response.on("end", () =>
        resolve({ status: response.statusCode, type: response.headers["content-type"], body })
      );
    })
      .on("error", reject)
      .end();
  });
}

const BASE = "/customer-apps/acme/store/";

describe("a build served on this machine", () => {
  it("is served where the platform serves it, on the loopback interface", () => {
    expect(served.url).toMatch(/^http:\/\/127\.0\.0\.1:\d+\/customer-apps\/acme\/store\/$/);
  });

  it("answers on that one address of this machine", async () => {
    await expect(get(BASE, "::1")).rejects.toThrow();
  });

  it("answers a file as itself and any other path with the page, told who it is", async () => {
    expect(await get(`${BASE}assets/app.js?v=1`)).toEqual({
      status: 200,
      type: "text/javascript; charset=utf-8",
      body: "run()"
    });
    for (const path of ["", "stores/12"]) {
      const page = await get(`${BASE}${path}`);
      expect(page.body).toContain("root</body>");
      expect(page.body).toMatch(
        /<script>window\.__OXY_APP__=.*"slug":"store".*<\/script><\/head>/s
      );
    }
    expect((await get(`${BASE}help`)).body).toContain("help</body>");
  });

  it("has no data and runs no function", async () => {
    for (const path of ["/api/user", `${BASE}fn/save`, `${BASE}__oxy/build`]) {
      expect((await get(path)).status).toBe(503);
    }
  });

  it("serves nothing outside the build", async () => {
    for (const path of [
      `${BASE}../secret.txt`,
      `${BASE}..%2fsecret.txt`,
      `${BASE}%2e%2e/secret.txt`
    ]) {
      expect((await get(path)).body).not.toContain("not the build's");
    }
  });

  it("refuses a folder that holds no page", async () => {
    await expect(serveBuild(dir, "acme/store")).rejects.toThrow("no index.html");
  });
});
