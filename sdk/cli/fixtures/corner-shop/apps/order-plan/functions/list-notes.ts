interface Ctx {
  oltp: { query(sql: string, params?: unknown[]): Promise<Array<Record<string, unknown>>> };
}

export default async function handler(_req: unknown, ctx: Ctx) {
  // `priority` is numeric, and the platform gives numeric back only as text.
  const notes = await ctx.oltp.query(
    "SELECT id, text, priority::text AS priority FROM notes ORDER BY id DESC"
  );
  return Response.json({ notes });
}
