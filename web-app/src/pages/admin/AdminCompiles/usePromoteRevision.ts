import { toast } from "sonner";
import { usePromoteCompile } from "@/hooks/api/compiles";

/**
 * Promote one revision by hand, behind the confirm that says what it does. Shared by the
 * timeline's row and the browser's revision pane, so the warning cannot differ between
 * the two ways to the same rollback.
 */
export function usePromoteRevision(): {
  promote: (revisionId: string) => void;
  isPending: boolean;
} {
  const mutation = usePromoteCompile();
  const promote = (revisionId: string) => {
    if (
      !window.confirm(
        `Repoint this workspace to revision ${revisionId.slice(0, 8)}? This is a manual ` +
          "rollback — the runtime will immediately serve this revision's definitions."
      )
    )
      return;
    mutation.mutate(revisionId, {
      onSuccess: () => toast.success("Workspace repointed to this revision."),
      onError: (e: unknown) => toast.error(e instanceof Error ? e.message : "Promote failed")
    });
  };
  return { promote, isPending: mutation.isPending };
}
