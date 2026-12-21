# Invoice Reader: `ctx.llm.complete` example

An Oxy Function that reads a supplier invoice, given as text (an email body) or as a PDF
or picture stored in the app's storage, and returns its fields. It leaves anything uncertain to a person.
The model call is made by the host with the workspace's own model, so the app holds
no provider SDK and no key, and never calls `ctx.fetch`.

## Turn it on

Two lines on the function's entry in [`oxy-app.json`](oxy-app.json):

```json
"read-invoice": {
  "route": true, "timeoutSeconds": 60,
  "llm": { "enabled": true }, "storage": { "read": true }
}
```

Without `llm`, `ctx.llm.complete` throws `LlmCapabilityMissing`. `storage.read` is needed only
for a stored file: a request with a `storageKey` and no `storage.read` throws
`StorageCapabilityMissing`, the words `ctx.storage.get` uses.

## Request and reply

[`functions/read-invoice.ts`](functions/read-invoice.ts) takes `{ "text": "<invoice>" }` or
`{ "storageKey": "<key>" }` (a PDF or PNG, JPEG, GIF or WebP picture already in the app's
storage; the key is the full one `ctx.storage.getUploadUrl` or `put` returned, such as
`customer-app-storage/<app id>/invoices/hf-2291-ab12cd34.pdf`, not the pathname) and calls the model once, with
a JSON schema for vendor, invoice number, date, currency, total and line items. The file is
sent as a `document` or `image` block: the host reads it, so its bytes never enter the
function. A request with neither is refused with a 400 before any model call. A key outside the app's storage is refused as `ctx.storage` refuses it; a missing key, or a file
that is not what its name says (the host looks at the bytes), is a 400 with the host's words;
a model that reads no PDFs is a 422.

```json
{
  "status": "needs_review",
  "invoice": { "vendor": "Northwind Packaging", "invoiceNumber": "NP-0457", "total": 242.5, "...": "..." },
  "reasons": ["The line amounts add up to 222.50, but the total is 242.50."],
  "model": "claude-sonnet",
  "usage": { "inputTokens": 410, "outputTokens": 120, "cacheReadTokens": 0, "cacheWriteTokens": 0 }
}
```

`status` is `needs_review` when the model's answer has no JSON (the reason says why, for
example it was cut at `maxTokens`), when a required field is missing, or when the line
amounts differ from the total by more than one cent. Otherwise it is `read`. The parsed
`invoice` is returned either way, so a person can correct it.

[`samples/`](samples) holds two invoices: `clean.txt` and `mismatch.txt`, whose lines
do not add up.

## What an admin sees

In the app console, the Functions page has a "Model calls" panel: calls, failures,
tokens and estimated cost, by function and environment. Counts only, never prompts or
answers. The panel has a pause. While an app is paused, its calls fail with `LlmPaused`;
this function turns that into a message for the person using the app (HTTP 503). Other
`Llm*` errors (`LlmCallLimit`, `LlmFailed`, `LlmUnavailable`, and so on) propagate.

## Limits

- At most 20 `ctx.llm.complete` calls per invocation (`LlmCallLimit`). This function makes one.
- At most 10 `document` and `image` blocks per call (this function sends one), within the
  provider's own bounds (a PDF's pages and size, a picture's size) checked before sending.
- Text up to 1 MiB, schema up to 64 KiB, `maxTokens` up to 32000.

## Tests

[`sdk/typescript/src/testing/invoice-reader.example.test.ts`](../../../sdk/typescript/src/testing/invoice-reader.example.test.ts)
runs the function against the SDK's testing context, answering `ctx.llm.complete` from
the `llm` option. It lives in `sdk/typescript` because this example has no package of its
own, and CI already runs that package's tests (`vitest run`). The example is also
linted by `sdk/cli`'s first-party-apps test. Run the first with `pnpm test` in
`sdk/typescript`.

## Try it

This cannot be published against a deployment that does not have `ctx.llm.complete`
yet. Once the platform change is deployed, publish to a sandbox of your own and call it
(commands as in the `oxy-custom-apps` skill; `<org>` is your org, `<handle>` yours):

```bash
oxyc env create <org>/invoice-reader dev-<handle> --env dev --json
oxyc publish --env dev --app-env dev-<handle> --json
oxyc fn call <org>/invoice-reader read-invoice --app-env dev-<handle> --env dev \
  --data "{\"text\": $(jq -Rs . samples/mismatch.txt)}" --json
```

Then open the app's console, Functions page, "Model calls".
