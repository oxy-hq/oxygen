// `@oxy-hq/sdk/pipelines` — what a pipeline source function imports:
// `definePipelineSource`, `PipelineSourceError` and the page types. Pure TS, no
// React, no `process`, `window`, `Buffer`, `TextEncoder` or timers; its own entry
// because a function must not import a runtime value from the `@oxy-hq/sdk`
// root, which pulls React into the isolate. Guarded by `index.test.ts`.
export type {
  PipelinePage,
  PipelinePageInput,
  PipelinePageLimits,
  PipelinePageRefusal,
  PipelinePageRequest,
  PipelineRecord,
  PipelineResourceHandler,
  PipelineSourceDefinition
} from "../custom-app/pipeline-source";
export {
  CEILING_PIPELINE_PAGE_LIMITS,
  checkPipelinePage,
  DEFAULT_PIPELINE_PAGE_LIMITS,
  definePipelineSource,
  enforcedPipelineLimits,
  PipelineSourceError,
  pipelineRefusal,
  resolvePipelineLimits,
  utf8Length
} from "../custom-app/pipeline-source";
