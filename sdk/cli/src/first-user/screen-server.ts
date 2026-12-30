/**
 * The screen as tools for Claude Code: a small MCP server on this machine, open
 * for as long as one run lasts.
 *
 * It answers on the loopback interface only, at an address nobody can guess,
 * and gives nothing but the moves of `moves.ts` and the picture after each.
 */

import { randomUUID } from "node:crypto";
import type { IncomingMessage, ServerResponse } from "node:http";
import { Server } from "@modelcontextprotocol/sdk/server/index.js";
import { StreamableHTTPServerTransport } from "@modelcontextprotocol/sdk/server/streamableHttp.js";
import {
  CallToolRequestSchema,
  type CallToolResult,
  ListToolsRequestSchema,
  type Tool
} from "@modelcontextprotocol/sdk/types.js";
import { onThisMachine } from "../local-app/serve.js";
import type { ScreenAddress } from "./claude.js";
import { type Given, MOVES, type Move, movesOn } from "./moves.js";
import type { Screen } from "./screen.js";

export interface ServedScreen extends ScreenAddress {
  close(): Promise<void>;
}

const WHY = {
  type: "string",
  description: "why you do this, in your own words, at most ten: it is the caption of the picture"
};

function toolOf(name: string): Tool {
  const { what, takes } = MOVES[name] as Move;
  const properties = { ...takes, why: WHY };
  return {
    name,
    description: `${what} You get the picture of the screen after it.`,
    inputSchema: { type: "object", properties, required: Object.keys(properties) }
  };
}

function serverFor(screen: Screen): Server {
  const server = new Server({ name: "screen", version: "1" }, { capabilities: { tools: {} } });
  const tools = movesOn(screen.viewport).map(toolOf);
  server.setRequestHandler(ListToolsRequestSchema, async () => ({ tools }));
  server.setRequestHandler(CallToolRequestSchema, async ({ params }): Promise<CallToolResult> => {
    const { words, png } = await screen.move(params.name, (params.arguments ?? {}) as Given);
    const text = { type: "text" as const, text: words };
    if (!png) return { content: [text] };
    const data = png.toString("base64");
    return { content: [{ type: "image", data, mimeType: "image/png" }, text] };
  });
  return server;
}

/** One server for each request, so that nothing is kept between them but the screen. */
async function answer(screen: Screen, request: IncomingMessage, response: ServerResponse) {
  const transport = new StreamableHTTPServerTransport({
    sessionIdGenerator: undefined,
    enableJsonResponse: true
  });
  const server = serverFor(screen);
  response.once("close", () => {
    server.close().catch(() => undefined);
  });
  await server.connect(transport);
  await transport.handleRequest(request, response);
}

/** Serve the moves of `screen`. The caller closes it. */
export async function serveScreen(screen: Screen): Promise<ServedScreen> {
  const path = `/${randomUUID()}`;
  const { origin, close } = await onThisMachine((request, response) => {
    // There is no stream of news to follow, which is what a GET asks for.
    if (request.url !== path || request.method !== "POST") response.writeHead(405).end();
    else answer(screen, request, response).catch(() => response.destroy());
  });
  return { url: origin + path, tools: movesOn(screen.viewport), close };
}
