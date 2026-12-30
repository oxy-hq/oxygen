import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StreamableHTTPClientTransport } from "@modelcontextprotocol/sdk/client/streamableHttp.js";
import { expect, it, onTestFinished } from "vitest";
import { DESK, PHONE, type Viewport } from "../local-app/pages.js";
import type { Given } from "./moves.js";
import type { Shown } from "./screen.js";
import { serveScreen } from "./screen-server.js";

/** Serves a screen that writes down its moves and answers each with `shown`. */
async function connected(viewport: Viewport, shown: Shown) {
  const moves: Array<[string, Given]> = [];
  const served = await serveScreen({
    viewport,
    steps: [],
    move: async (name, given) => {
      moves.push([name, given]);
      return shown;
    }
  });
  onTestFinished(() => served.close());
  const client = new Client({ name: "test", version: "1" });
  await client.connect(new StreamableHTTPClientTransport(new URL(served.url)));
  return { client, moves, served };
}

it("the AI has the moves of the screen and nothing else, and gets a picture after each", async () => {
  const png = Buffer.from("a picture");
  const { client, moves, served } = await connected(DESK, { words: "This is picture 2.", png });
  const { tools } = await client.listTools();
  const names = ["look", "press", "point_at", "type", "key", "choose", "scroll", "back"];
  expect(tools.map(({ name }) => name)).toEqual(names);
  expect(served.tools).toEqual(names);
  for (const { inputSchema } of tools) expect(inputSchema.required).toContain("why");
  const given = { x: 10, y: 20, why: "to see" };
  const { content } = await client.callTool({ name: "press", arguments: given });
  expect(moves).toEqual([["press", given]]);
  expect(content).toEqual([
    { type: "image", data: png.toString("base64"), mimeType: "image/png" },
    { type: "text", text: "This is picture 2." }
  ]);
});

it("the screen is at one address that nobody can guess, on this machine only", async () => {
  // A finger cannot point without a press.
  const { served } = await connected(PHONE, { words: "" });
  expect(served.tools).not.toContain("point_at");
  const { hostname, origin, pathname } = new URL(served.url);
  expect(hostname).toBe("127.0.0.1");
  expect(pathname).toMatch(/^\/[0-9a-f-]{36}$/);
  expect((await fetch(origin, { method: "POST", body: "{}" })).status).toBe(405);
});
