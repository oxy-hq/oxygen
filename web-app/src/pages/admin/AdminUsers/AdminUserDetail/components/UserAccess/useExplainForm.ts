import { useState } from "react";
import { useAccessCatalog } from "@/hooks/api/access/useAccessCatalog";
import { useExplainAccess } from "@/hooks/api/access/useUserAccess";
import type { ExplainEnvironment, UserAccess } from "@/types/accessControl";
import {
  buildExplainRequest,
  defaultTargetId,
  explainBlocker,
  isExplainable,
  targetKindOf,
  targetOptions
} from "./explainModel";

/** The "Can this person…" card's inputs and its one question. */
export const useExplainForm = (userId: string, access: UserAccess | undefined) => {
  const catalog = useAccessCatalog();
  const explain = useExplainAccess();
  const [action, setActionId] = useState("");
  const [targetId, setTargetId] = useState("");
  const [environment, setEnvironment] = useState<ExplainEnvironment>("production");

  const target = action ? targetKindOf(catalog.data?.actions, action) : null;
  const kind = target && isExplainable(target) ? target : null;
  const blocker = explainBlocker(action, target, targetId);

  // A new question clears the old answer, so a result never sits under inputs it was not for.
  const setAction = (next: string) => {
    const nextTarget = targetKindOf(catalog.data?.actions, next);
    setActionId(next);
    setTargetId(
      defaultTargetId(nextTarget && isExplainable(nextTarget) ? nextTarget : null, access)
    );
    explain.reset();
  };
  const changeTarget = (next: string) => {
    setTargetId(next);
    explain.reset();
  };
  const changeEnvironment = (next: ExplainEnvironment) => {
    setEnvironment(next);
    explain.reset();
  };

  const submit = () => {
    if (!kind || blocker) return;
    explain.mutate(buildExplainRequest({ userId, action, kind, targetId, environment }));
  };

  return {
    catalog,
    explain,
    action,
    setAction,
    targetId,
    setTargetId: changeTarget,
    environment,
    setEnvironment: changeEnvironment,
    target,
    kind,
    options: targetOptions(kind, access),
    blocker,
    submit
  };
};

export type ExplainForm = ReturnType<typeof useExplainForm>;
