// A receipt sent to the app's address (r5): reads the total out of the message
// and keeps it under the mail's own id, so the same message run twice is kept
// once. Mail without a total fails, which is how the console's Mail page is
// shown a failed message.
const TOTAL = /total[^0-9]{0,20}([0-9]+(?:[.,][0-9]{2})?)/i;

export default async (req, ctx) => {
  const input = JSON.parse(req.body || "{}");
  const mail = input._trigger === "mail" ? input.mail : null;
  if (!mail) return Response.json({ error: "this function takes mail" }, { status: 400 });

  const stored = mail.text ? await ctx.storage.get(mail.text.key) : null;
  const found = TOTAL.exec(stored ? stored.body : "");
  if (!found) throw new Error("no total found in this message");

  const total = Number(found[1].replace(",", "."));
  await ctx.storage.put(
    `receipts/${mail.id}.json`,
    JSON.stringify({ total, files: mail.attachments.map((file) => file.name) }),
    { contentType: "application/json", allowOverwrite: true }
  );
  return Response.json({ total });
};
