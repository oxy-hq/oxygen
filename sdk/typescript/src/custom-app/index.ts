// Customer-app bundle helpers — manifest loading + query execution.
//
// Customer apps are static bundles served by oxy at
// `app.oxygen-hq.com/customer-apps/<org_slug>/<app_slug>/`. They commit a
// `public/oxy-app.json` declaring their identity (slug, orgSlug,
// projectId), then call `useQuery` inside React components to run SQL
// queries against the linked project.
//
// Minimal usage:
//
// ```ts
// import { OxyAppProvider, useQuery } from "@oxy-hq/sdk";
//
// function App() {
//   return <OxyAppProvider><Dashboard /></OxyAppProvider>;
// }
// function Dashboard() {
//   const { rows, columns, loading, error } = useQuery({ sql: "SELECT * FROM orders LIMIT 10" });
//   ...
// }
// ```
//
// The server's custom-app query endpoints are the contract these mirror.

// One-call agent asks: start an ask and wait for its answer.
export type { OxyAppsApi, OxyCallerInfo, OxyHandedFile } from "./apps-api";
export type { AskOptions, AskResult, AskStatus } from "./ask";
export { askAgent, MAX_ASK_WAIT_SECONDS, useAskAgent } from "./ask";
export { base64ToBytes, bytesToBase64 } from "./base64";
export type { CustomAppDebugSnapshot } from "./debug";
export { getCustomAppDebug } from "./debug";
export type { CustomAppErrorReport } from "./errors";
export { apiErrorFromResponse, interpretCustomAppError, OxyApiError } from "./errors";
export type {
  EmailAttachment,
  EmailSendInput,
  EmailSendResult,
  LlmCompleteRequest,
  LlmCompleteResult,
  LlmContentBlock,
  LlmDocumentBlock,
  LlmImageBlock,
  LlmTextBlock,
  LlmUsage,
  NotifyInput,
  NotifyResult,
  NotifyTarget,
  OxyAirhouseApi,
  OxyAirwayApi,
  OxyCryptoApi,
  OxyDeliveryInfo,
  OxyEmailApi,
  OxyEvent,
  OxyEventsApi,
  OxyFetchResult,
  OxyFrontlineApi,
  OxyFunctionApp,
  OxyFunctionContext,
  OxyFunctionDevice,
  OxyFunctionHandler,
  OxyFunctionRequest,
  OxyFunctionRow,
  OxyFunctionUser,
  OxyHmacInput,
  OxyIdentityKind,
  OxyKioskDevice,
  OxyKioskDeviceCreate,
  OxyKioskEnrolLink,
  OxyLlmApi,
  OxyMathApi,
  OxyOltpApi,
  OxyOltpTransaction,
  OxyOrgAssignment,
  OxyOrgPlace,
  OxyOrgTeam,
  OxyOxygenApi,
  OxyPlatformApi,
  OxyPlatformFacts,
  OxyPlatformOrg,
  OxyPlatformWeek,
  OxyPosition,
  OxyReach,
  OxySecretsApi,
  OxySemanticApi,
  OxySourceReport,
  OxySourceUploadsApi,
  OxyStorageApi,
  OxyTransaction,
  OxyUploadedReport,
  OxyVerifyHmacInput,
  OxyWarehouseApi,
  StorageDownloadUrl,
  StorageListPage,
  StorageObject,
  StoragePutOptions,
  StoragePutResult,
  StorageUploadUrl,
  StorageUploadUrlInput
} from "./function-context";
// The SSE reader's types. `FunctionError` carries `status` and `body` for a
// function that answered a non-2xx, and without this line a TypeScript consumer
// gets `unknown` from a `catch` and has to hand-roll the shape — which makes
// the whole point of surfacing the status unreachable from the public API.
export type { FunctionError, FunctionLog, FunctionResult } from "./function-sse";
// The org's home layout document and the description of the home.
export type {
  HomeCatalogEntry,
  HomeDescribedSection,
  HomeDescribedWidget,
  HomeDescription,
  HomeLayout,
  HomeLayoutAppsSection,
  HomeLayoutInsightsSection,
  HomeLayoutItem,
  HomeLayoutProblem,
  HomeLayoutSection,
  HomeLayoutWidgetsSection,
  HomeLayoutWrite,
  HomeWidgetApp,
  WidgetSize
} from "./home-layout";
export type {
  OxyAppEnvironment,
  OxyInjectedAppConfig,
  OxyInjectedInsights,
  OxySurveyWidget
} from "./inject";
export { readAppEnvironment, readInjectedAppConfig } from "./inject";
export type { OxyAppLogger, OxyAppLogLevel } from "./logger";
export { getOxyAppLogger, setOxyAppLogger } from "./logger";
export type {
  OxyInboundMail,
  OxyMailAttachment,
  OxyMailContext,
  OxyMailInput,
  OxyMailPart,
  OxyMailSkipped,
  OxyMailVerdict,
  OxyMailVerdicts
} from "./mail";
export { mailFromRequest } from "./mail";
// The manifest's types. The rules, the generated JSON Schema and the validator
// are `@oxy-hq/sdk/manifest` — pure TS, for Node tools — not the root entry.
export type {
  LoadManifestOptions,
  NotificationLevel,
  OxyAppAirwayStepManifest,
  OxyAppAskManifest,
  OxyAppBuildManifest,
  OxyAppCacheManifest,
  OxyAppChecksManifest,
  OxyAppConcurrencyManifest,
  OxyAppDecisionsCapability,
  OxyAppEmailCapability,
  OxyAppEnabledCapability,
  OxyAppEnvDeclaration,
  OxyAppEnvironmentManifest,
  OxyAppFetchManifest,
  OxyAppFrontlineCapability,
  OxyAppFunctionManifest,
  OxyAppInsightsManifest,
  OxyAppMailManifest,
  OxyAppManifest,
  OxyAppMigrationsManifest,
  OxyAppNonProductionManifest,
  OxyAppNotificationAction,
  OxyAppNotificationCategory,
  OxyAppNotificationKind,
  OxyAppNotificationsManifest,
  OxyAppNotifyCapability,
  OxyAppNotifyKindCapability,
  OxyAppOrgCapability,
  OxyAppOxygenCapability,
  OxyAppPerformanceManifest,
  OxyAppPipelineColumn,
  OxyAppPipelineColumnType,
  OxyAppPipelineDisposition,
  OxyAppPipelineLimits,
  OxyAppPipelineManifest,
  OxyAppPipelineResource,
  OxyAppPipelinesManifest,
  OxyAppPlatformCapability,
  OxyAppReactiveManifest,
  OxyAppRetentionRule,
  OxyAppRetriesManifest,
  OxyAppSecretsCapability,
  OxyAppSourceUploadsCapability,
  OxyAppStorageCapability,
  OxyAppStorageManifest,
  OxyAppSurvey,
  OxyAppSurveyQuestion,
  OxyAppWebhookManifest,
  ResolvedCustomAppManifest
} from "./manifest";
export {
  _resetCustomAppManifestCacheForTest,
  loadCustomAppManifest
} from "./manifest";
// Metric-tree analysis hooks (drivers / what-if / RCA / opportunity sizing /
// scenario forecasting)
export type {
  MetricTreeHookResult,
  UseMetricTreeOpts,
  UsePredictOpts
} from "./metric-tree-hooks";
export {
  useBaseline,
  useDistribution,
  useExplain,
  useMetricTree,
  useOpportunity,
  usePredict,
  useProjection,
  useSensitivity,
  useTimeDimensions
} from "./metric-tree-hooks";
// The in-app inbox: the person's notifications, read from inside the app
export type {
  NotificationAction,
  NotificationApp,
  NotificationCategoryRef,
  NotificationGroup,
  NotificationItem,
  NotificationsFilter,
  NotificationsPage,
  NotificationsScope
} from "./notifications";
export { collapseThreads } from "./notifications";
export type { NotificationsBellProps } from "./notifications-bell";
export { NotificationsBell } from "./notifications-bell";
export type { UseNotificationsOptions, UseNotificationsResult } from "./notifications-hooks";
export { useNotifications } from "./notifications-hooks";
// Pipeline sources. A function imports them from `@oxy-hq/sdk/pipelines`, never
// a runtime value from this root (it pulls React into the isolate).
export type {
  PipelinePage,
  PipelinePageInput,
  PipelinePageLimits,
  PipelinePageRequest,
  PipelineRecord,
  PipelineResourceHandler,
  PipelineSourceDefinition
} from "./pipeline-source";
export {
  DEFAULT_PIPELINE_PAGE_LIMITS,
  definePipelineSource,
  PipelineSourceError
} from "./pipeline-source";
export type {
  AgentArtifact,
  AgentRunEvent,
  AgentRunState,
  AgentSqlArtifact,
  AppFetcher,
  OxyAnswerProps,
  OxyAppProviderProps,
  OxyChatProps,
  ProcedureProgress,
  ProcedureResult,
  ProcedureRunState,
  SemanticArrayOp,
  SemanticDateRangeOp,
  SemanticFilter,
  SemanticScalarOp,
  SemanticTimeDimension,
  UseAgentRunInput,
  UseAgentRunResult,
  UseFunctionResult,
  UseProcedureRunInput,
  UseProcedureRunOpts,
  UseProcedureRunResult,
  UseQueryInput,
  UseQueryOpts,
  UseQueryResult,
  UseSemanticQueryInput,
  UseSemanticQueryOpts,
  UseSemanticQueryResult
} from "./react";
// React provider + hooks
export {
  OxyAnswer,
  OxyAppProvider,
  OxyChat,
  useAgentRun,
  useFunction,
  useOxyApp,
  useProcedureRun,
  useQuery,
  useResolvedManifest,
  useSemanticQuery,
  useTrackEvent
} from "./react";
export type { Room, RoomHandlers, RoomMember, RoomSnapshot, RoomStatus } from "./rooms";
export { ROOM_MAX_DATA_BYTES } from "./rooms";
export type { OxyReplayApi, OxySessionTags } from "./session-tags";
export { tagSession } from "./session-tags";
// World-model hooks (graph / instances / driver-tree)
export { readJsonSseStream } from "./sse";
export type {
  OxyTaskEnqueued,
  OxyTaskHold,
  OxyTaskHoldApi,
  OxyTaskInfo,
  OxyTasksApi
} from "./tasks-api";
export type { AppUpdateState } from "./update-hooks";
export { useAppUpdate, useBusyWhile } from "./update-hooks";
export type { OxyUpdateAgent, OxyUpdateStatus } from "./updates";
export {
  CLIENT_BUILD_HEADER,
  holdUpdates,
  LIVE_BUILD_HEADER,
  readUpdateAgent,
  withClientBuild
} from "./updates";
export type { UseFunctionQueryResult } from "./use-function-query";
export { useFunctionQuery } from "./use-function-query";
export type { UseRoomOptions, UseRoomResult } from "./use-room";
export { joinRoom, useRoom } from "./use-room";
// Home widgets: the manifest block's types and the view a widget function
// returns (`import type { WidgetView } from "@oxy-hq/sdk"`). The checks are
// `@oxy-hq/sdk/manifest`.
export type {
  OxyAppWidget,
  OxyAppWidgetAction,
  OxyAppWidgetSize,
  WidgetActionResult,
  WidgetButton,
  WidgetInput,
  WidgetLevel,
  WidgetMetric,
  WidgetParamSchema,
  WidgetParamsSchema,
  WidgetParamType,
  WidgetParamValue,
  WidgetRow,
  WidgetRowState,
  WidgetTrend,
  WidgetView
} from "./widgets";
export type {
  UseMeasureBreakdownResult,
  UseWorldModelGraphResult,
  UseWorldModelInstancesOpts,
  UseWorldModelInstancesResult
} from "./world-model-hooks";
export {
  useMeasureBreakdown,
  useWorldModelGraph,
  useWorldModelInstances
} from "./world-model-hooks";
// World Model node interface (the `expand` / `drill` / `explain` / `size` paradigm)
export type {
  ExpandedNode,
  ExplainOpts,
  MetricHandle,
  MetricScope,
  SizeOpts,
  WorldModelApi
} from "./world-node";
export { createWorldModel, useWorldModel, WorldModelScopeUnsupportedError } from "./world-node";
