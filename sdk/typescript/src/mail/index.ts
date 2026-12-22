// `@oxy-hq/sdk/mail` — what a function that takes inbound mail imports: `mailFromRequest` and the
// mail types. Pure TS, no React, no `process`, `window`, `Buffer` or `TextEncoder` at load; its own
// entry because a function must not import a runtime value from the `@oxy-hq/sdk` root, which
// pulls React into the isolate (it is not Node). Guarded by `index.test.ts`.
export type {
  OxyInboundMail,
  OxyMailAttachment,
  OxyMailContext,
  OxyMailInput,
  OxyMailPart,
  OxyMailSkipped,
  OxyMailVerdict,
  OxyMailVerdicts
} from "../custom-app/mail";
export { mailFromRequest } from "../custom-app/mail";
