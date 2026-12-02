import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle
} from "@/components/ui/shadcn/dialog";
import { useAdminOrgOptions } from "@/hooks/api/featureFlags";
import type { FeatureFlag } from "@/services/api/featureFlags";
import { ChangeFooterButtons, RulesEditor, ServeSwitch } from "./components/ChangeDialogParts";
import { patchSentence } from "./rules";
import { useFlagChange } from "./useFlagChange";

/**
 * Change one flag: whether it is served at all, and (for a per-org flag) who gets which
 * variant. Mount it per edit so the draft starts fresh.
 *
 * This is the only place a flag is written. Nothing is sent until Save, and the line
 * above Save says what it will do — the list it opens from is read-only by design.
 */
export function RulesDialog({ flag, onClose }: { flag: FeatureFlag; onClose: () => void }) {
  const change = useFlagChange(flag, onClose);
  const { orgs } = useAdminOrgOptions();

  return (
    <Dialog open onOpenChange={(open) => !open && !change.pending && onClose()}>
      <DialogContent
        className='max-h-[85vh] gap-5 overflow-y-auto sm:max-w-lg'
        data-testid='feature-flag-rules-dialog'
      >
        <DialogHeader>
          <DialogTitle>
            Change <span className='font-mono'>{flag.key}</span>
          </DialogTitle>
          <DialogDescription className='text-xs'>
            {flag.per_org
              ? "Orgs and people listed here get their variant; everyone else gets the rule under Everyone else."
              : "A global flag: one answer for every org."}
          </DialogDescription>
        </DialogHeader>

        <ServeSwitch flag={flag} change={change} />

        {flag.targeting_error && (
          <p className='text-destructive text-xs' data-testid='feature-flag-rules-stored-error'>
            Stored rules can't be served: {flag.targeting_error}. Save to replace them.
          </p>
        )}

        {flag.per_org && <RulesEditor flag={flag} change={change} orgs={orgs} />}

        {change.error && (
          <p
            className='text-destructive text-xs'
            role='alert'
            data-testid='feature-flag-rules-error'
          >
            {change.error}
          </p>
        )}

        <p className='text-xs' data-testid='feature-flag-change-summary'>
          {patchSentence(flag, change.patch)}
        </p>

        <DialogFooter className='sm:justify-between'>
          <ChangeFooterButtons flag={flag} change={change} onClose={onClose} />
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
