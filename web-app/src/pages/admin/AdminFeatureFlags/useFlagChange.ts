import { isAxiosError } from "axios";
import { useState } from "react";
import { toast } from "sonner";
import { useUpdateFeatureFlag } from "@/hooks/api/featureFlags";
import type { FeatureFlag } from "@/services/api/featureFlags";
import { draftFromFlag, draftTargeting, isSplitValid, patchFor } from "./rules";

function serverMessage(err: unknown): string {
  if (isAxiosError(err)) return err.response?.data?.error ?? err.message;
  return err instanceof Error ? err.message : "Failed to save rules.";
}

/**
 * The change dialog's state: the serve switch, the rules draft, a pending Clear, and the
 * PATCH they add up to. Nothing is sent until `save`, and `patch` is `null` (Save
 * disabled) while nothing differs from what is stored.
 */
export function useFlagChange(flag: FeatureFlag, onClose: () => void) {
  const update = useUpdateFeatureFlag();
  const [enabled, setEnabled] = useState(flag.enabled);
  const [draft, setDraft] = useState(() => draftFromFlag(flag));
  const [cleared, setCleared] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const draftValid = draft.mode === "variant" || isSplitValid(draft.percents);
  const patch = patchFor(flag, enabled, draftTargeting(flag, draft, cleared));

  const save = () => {
    if (!patch) return;
    setError(null);
    update.mutate(
      { key: flag.key, ...patch },
      {
        onSuccess: (updated) => {
          toast.success(
            `Saved ${updated.key}: ${updated.enabled ? "served" : "off for everyone"}.`
          );
          onClose();
        },
        onError: (err) => setError(serverMessage(err))
      }
    );
  };

  return {
    enabled,
    setEnabled,
    draft,
    setDraft,
    cleared,
    setCleared,
    error,
    patch,
    pending: update.isPending,
    canSave: !update.isPending && draftValid && patch !== null,
    save
  };
}

export type FlagChange = ReturnType<typeof useFlagChange>;
