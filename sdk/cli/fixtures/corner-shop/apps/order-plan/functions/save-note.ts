interface Ctx {
  oltp: { exec(sql: string, params?: unknown[]): Promise<number> };
}

export default async function handler(req: { body: string }, ctx: Ctx) {
  const { text, priority } = JSON.parse(req.body) as { text?: string; priority?: number };
  if (!text?.trim()) return Response.json({ message: "Write something first." }, { status: 400 });
  // `priority` is numeric, and the platform binds numeric only as text.
  await ctx.oltp.exec("INSERT INTO notes (text, priority) VALUES ($1, $2::text::numeric)", [
    text.trim(),
    String(priority ?? 1)
  ]);
  return Response.json({ saved: true });
}
