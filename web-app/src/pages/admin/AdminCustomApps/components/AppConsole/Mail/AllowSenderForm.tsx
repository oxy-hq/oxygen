import { useState } from "react";
import { useForm } from "react-hook-form";
import { ConfirmDialog } from "@/components/settings/SettingsDialog/sections/organization/ApiAccess/shared/ConfirmDialog";
import { Button } from "@/components/ui/shadcn/button";
import { Input } from "@/components/ui/shadcn/input";
import { useAllowSender } from "@/hooks/api/customApps/useAppMail";
import { environmentLabel } from "../../AppDetail/components/Secrets/environmentLabel";
import { refusalMessage } from "./mailModel";
import { SenderWarning } from "./SenderWarning";

/**
 * One input, one button, and a confirm. The server says what a pattern may be; its
 * refusal shows under the input, which keeps what was typed.
 */
export const AllowSenderForm = ({
  appId,
  environment,
  receiver
}: {
  appId: string;
  environment: string;
  receiver: string | null;
}) => {
  const allow = useAllowSender(appId, environment);
  const { register, handleSubmit, reset } = useForm({ defaultValues: { pattern: "" } });
  // `open` is apart from the pattern, so the title stays while the dialog animates out.
  const [asked, setAsked] = useState({ open: false, pattern: "" });
  const close = () => setAsked((last) => ({ ...last, open: false }));
  const submit = handleSubmit(({ pattern }) => {
    if (pattern.trim()) setAsked({ open: true, pattern: pattern.trim() });
  });
  const confirm = () => allow.mutate(asked.pattern, { onSuccess: () => reset(), onSettled: close });

  return (
    <form className='mt-2 flex flex-col gap-1' onSubmit={submit}>
      <div className='flex gap-2'>
        <Input
          {...register("pattern")}
          aria-label='Address or domain to allow'
          placeholder='name@vendor.com or *@vendor.com'
          autoComplete='off'
          className='h-7 max-w-sm text-xs'
          data-testid='apps-console-mail-allow-input'
        />
        <Button
          type='submit'
          size='sm'
          className='h-7 text-xs'
          disabled={allow.isPending}
          data-testid='apps-console-mail-allow'
        >
          Allow
        </Button>
      </div>
      {allow.isError ? (
        <p
          role='alert'
          className='text-destructive text-xs'
          data-testid='apps-console-mail-allow-error'
        >
          {refusalMessage(allow.error, "Couldn't add the sender.")}
        </p>
      ) : null}
      <ConfirmDialog
        open={asked.open}
        onOpenChange={(open) => !open && close()}
        title={`Allow ${asked.pattern} in ${environmentLabel(environment)}?`}
        confirmLabel='Allow'
        isPending={allow.isPending}
        onConfirm={confirm}
        testId='apps-console-mail-allow-dialog'
      >
        <p>Mail that matches starts {receiver ?? "the function"} without being held.</p>
        <SenderWarning
          appId={appId}
          environment={environment}
          pattern={asked.open ? asked.pattern : null}
        />
      </ConfirmDialog>
    </form>
  );
};
