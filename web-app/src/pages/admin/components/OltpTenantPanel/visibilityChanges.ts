/** A schema as the visibility editor sees it: who writes it, and whether analytics reads it. */
export interface VisibilitySchema {
  schema: string;
  kind: string;
  writer_name: string;
  analytics_visible: boolean;
}

/** One change Save will make: `writer` is the `kind:name` ref the API takes. */
export interface VisibilityChange {
  schema: string;
  writer: string;
  visible: boolean;
}

/**
 * What the draft changes, in schema order. Only schemas whose checkbox differs from what
 * is stored, so an untouched editor saves nothing and the confirm can list exactly what
 * an analyst will gain or lose.
 */
export function visibilityChanges(
  schemas: readonly VisibilitySchema[],
  draft: Readonly<Record<string, boolean>>
): VisibilityChange[] {
  return schemas.flatMap((s) => {
    const next = draft[s.schema] ?? s.analytics_visible;
    return next === s.analytics_visible
      ? []
      : [{ schema: s.schema, writer: `${s.kind}:${s.writer_name}`, visible: next }];
  });
}
