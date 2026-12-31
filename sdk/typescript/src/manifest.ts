// `@oxy-hq/sdk/manifest` — the `oxy-app.json` contract, as a value.
//
// Pure TypeScript: no React, no DOM, nothing past ES2020. Its own entry so a
// Node tool (`oxyc`, the Vite plugin) can take the schema, the name rules and
// the validator without the browser half of the SDK — the two packages that
// used to carry byte copies of `notification-catalog.ts` now import it here.

export {
  checkFunctionSchema,
  checkFunctionSchemas,
  FUNCTION_SCHEMA_DIALECT,
  FUNCTION_SCHEMA_KEYS,
  FUNCTION_SCHEMA_KEYWORDS,
  FUNCTION_SCHEMA_MAX_BYTES,
  FUNCTION_SCHEMA_MAX_DEPTH,
  FUNCTION_SCHEMA_TYPES,
  type FunctionSchemaFinding,
  type FunctionSchemaProblem,
  serializedSchemaBytes
} from "./custom-app/function-schema";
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
} from "./custom-app/home-layout";
export type { OxyAppMailManifest } from "./custom-app/manifest-mail-rule";
export {
  checkPipelines,
  isPipelineColumnType,
  isPipelineSource,
  isValidPipelineName,
  isValidPipelineResourceName,
  MAX_PIPELINE_NAME_LEN,
  MAX_PIPELINES,
  MAX_RESOURCE_NAME_LEN,
  type OxyAppPipelineColumn,
  type OxyAppPipelineColumnType,
  type OxyAppPipelineDisposition,
  type OxyAppPipelineLimits,
  type OxyAppPipelineManifest,
  type OxyAppPipelineResource,
  type OxyAppPipelinesManifest,
  PIPELINE_CEILING_LIMITS,
  PIPELINE_COLUMN_TYPES,
  PIPELINE_DEFAULT_LIMITS,
  PIPELINE_NAME_PATTERN,
  type PipelineCheckId,
  type PipelineFinding,
  RESOURCE_NAME_PATTERN,
  suggestPipelineColumnType
} from "./custom-app/manifest-pipeline-rule";
export {
  FUNCTION_NAME_PATTERN,
  FUNCTION_NAME_RULE,
  isValidFunctionName,
  isValidScreenPath,
  isValidSlug,
  SCREEN_PATH_MAX_LEN,
  SCREEN_PATH_PATTERN,
  SCREEN_PATH_RULE,
  SCREENS_MAX,
  SLUG_MAX_LEN,
  SLUG_PATTERN,
  SLUG_RULE
} from "./custom-app/manifest-rules";
export {
  type ManifestSchemaDocument,
  type ManifestSchemaNode,
  OXY_APP_SCHEMA,
  OXY_APP_SCHEMA_FILE,
  OXY_APP_SCHEMA_URL
} from "./custom-app/manifest-schema";
export type {
  OxyAppAirwayStepManifest,
  OxyAppAskManifest,
  OxyAppBuildManifest,
  OxyAppCacheManifest,
  OxyAppChecksManifest,
  OxyAppConcurrencyManifest,
  OxyAppDecisionsCapability,
  OxyAppDecisionUse,
  OxyAppEmailCapability,
  OxyAppEnabledCapability,
  OxyAppEnvDeclaration,
  OxyAppEnvironmentManifest,
  OxyAppFetchManifest,
  OxyAppFrontlineCapability,
  OxyAppFunctionManifest,
  OxyAppJsonSchema,
  OxyAppJsonSchemaType,
  OxyAppManifest,
  OxyAppMigrationsManifest,
  OxyAppNonProductionManifest,
  OxyAppNotifyCapability,
  OxyAppNotifyKindCapability,
  OxyAppOrgCapability,
  OxyAppOxygenCapability,
  OxyAppPerformanceManifest,
  OxyAppPlatformCapability,
  OxyAppReactiveManifest,
  OxyAppRetentionRule,
  OxyAppRetriesManifest,
  OxyAppSecretsCapability,
  OxyAppSourceUploadsCapability,
  OxyAppStorageCapability,
  OxyAppStorageManifest,
  OxyAppWebhookManifest
} from "./custom-app/manifest-types";
export {
  isV1Manifest,
  type ManifestIssue,
  V1_MANIFEST_MESSAGE,
  validateOxyAppManifest
} from "./custom-app/manifest-validate";
export {
  type CatalogFinding,
  checkNotifications,
  humanizeNotificationName,
  isValidCategoryPath,
  isValidNotifyKind,
  type NotificationLevel,
  type OxyAppNotificationAction,
  type OxyAppNotificationCategory,
  type OxyAppNotificationKind,
  type OxyAppNotificationsManifest,
  type ResolvedNotificationKind,
  resolveNotificationKind
} from "./custom-app/notification-catalog";
export {
  checkWidgets,
  MAX_WIDGET_ACTIONS,
  MAX_WIDGET_PARAMS,
  MAX_WIDGET_REFRESH_AFTER_SECONDS,
  MAX_WIDGETS,
  MIN_WIDGET_REFRESH_AFTER_SECONDS,
  type OxyAppWidget,
  type OxyAppWidgetAction,
  type OxyAppWidgetSize,
  type WidgetActionResult,
  type WidgetButton,
  type WidgetCheckId,
  type WidgetFinding,
  type WidgetInput,
  type WidgetLevel,
  type WidgetMetric,
  type WidgetParamSchema,
  type WidgetParamsSchema,
  type WidgetParamType,
  type WidgetParamValue,
  type WidgetRow,
  type WidgetRowState,
  type WidgetTrend,
  type WidgetView
} from "./custom-app/widgets";
