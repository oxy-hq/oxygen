# Invoice Reader: `ctx.llm.complete` example

An Oxy Function that reads a supplier invoice given as text (an email body, or text
already pulled from a PDF) and returns its fields. It leaves anything uncertain to a person.
The model call is made by the host with the workspace's own model, so the app holds
no provider SDK and no key, and never calls `ctx.fetch`.

## Turn it on

One line on the function's entry in [`oxy-app.json`](oxy-app.json):

```json
"read-invoice": { "route": true, "timeoutSeconds": 60, "llm": { "enabled": true } }
```

Without it, `ctx.llm.complete` throws `LlmCapabilityMissing`.

## Request and reply

[`functions/read-invoice.ts`](functions/read-invoice.ts) takes `{ "text": "<invoice>" }`
and calls the model once, with a JSON schema for vendor, invoice number, date,
currency, total and line items. Empty text is refused with a 400 before any model call.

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
- Text only for now: a PDF or image has to be turned into text first.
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
