import { type ReactNode, useId } from "react";
import { useForm } from "react-hook-form";
import { Button } from "@/components/ui/shadcn/button";
import { DialogFooter } from "@/components/ui/shadcn/dialog";
import { Input } from "@/components/ui/shadcn/input";
import { Textarea } from "@/components/ui/shadcn/textarea";
import { useSendTestMail } from "@/hooks/api/customApps/useAppMail";
import useCurrentUser from "@/hooks/api/users/useCurrentUser";
import type { MailAnswer } from "@/types/appMail";
import { refusalMessage } from "./mailModel";
import { buildTestMessage, MAX_TEST_BYTES, newMessageId } from "./testMessage";

type Fields = { from: string; subject: string; text: string; files: FileList | null };

/** What the To header says when the deployment has no mail domain; nothing is sent to it. */
const NO_ADDRESS = "app@mail.invalid";
const TOO_LARGE = "The message is over 30 MB. Choose a smaller file.";

const toMessage = async (fields: Fields, to: string): Promise<string> => {
  const file = fields.files?.[0];
  return buildTestMessage({
    ...fields,
    to,
    file: file && {
      name: file.name,
      type: file.type,
      bytes: new Uint8Array(await file.arrayBuffer())
    },
    id: newMessageId(),
    date: new Date()
  });
};

/** From, subject, message and at most one file. The server's refusal shows above Send. */
export const SendTestForm = ({
  appId,
  environment,
  address,
  onSent
}: {
  appId: string;
  environment: string;
  address: string | null;
  onSent: (answer: MailAnswer) => void;
}) => {
  const send = useSendTestMail(appId, environment);
  const user = useCurrentUser();
  const { register, handleSubmit, formState, setError } = useForm<Fields>({
    defaultValues: { from: user.data?.email ?? "", subject: "", text: "", files: null }
  });
  const submit = handleSubmit(async (fields) => {
    const raw = await toMessage(fields, address ?? NO_ADDRESS);
    if (raw.length > MAX_TEST_BYTES) return setError("files", { message: TOO_LARGE });
    send.mutate(raw, { onSuccess: onSent });
  });
  const problem =
    formState.errors.from?.message ??
    formState.errors.files?.message ??
    (send.isError ? refusalMessage(send.error, "Couldn't send the test.") : null);
  const busy = send.isPending || formState.isSubmitting;

  return (
    <form className='flex flex-col gap-3' onSubmit={submit} noValidate>
      <Field label='From'>
        {(id) => (
          <Input
            {...register("from", {
              validate: (from) => /^\S+@\S+$/.test(from.trim()) || "Enter an email address."
            })}
            id={id}
            type='email'
            autoComplete='off'
            className='h-8 text-xs'
            data-testid='apps-console-mail-test-from'
          />
        )}
      </Field>
      <Field label='Subject'>
        {(id) => (
          <Input
            {...register("subject")}
            id={id}
            autoComplete='off'
            className='h-8 text-xs'
            data-testid='apps-console-mail-test-subject'
          />
        )}
      </Field>
      <Field label='Message'>
        {(id) => (
          <Textarea
            {...register("text")}
            id={id}
            className='max-h-60 text-xs md:text-xs'
            data-testid='apps-console-mail-test-message'
          />
        )}
      </Field>
      <Field label='File (optional)'>
        {(id) => (
          <Input
            {...register("files")}
            id={id}
            type='file'
            className='h-8 text-xs'
            data-testid='apps-console-mail-test-file'
          />
        )}
      </Field>
      {problem ? (
        <p
          role='alert'
          className='text-destructive text-xs'
          data-testid='apps-console-mail-test-error'
        >
          {problem}
        </p>
      ) : null}
      <DialogFooter>
        <Button type='submit' size='sm' disabled={busy} data-testid='apps-console-mail-test-send'>
          {busy ? "Sending…" : "Send"}
        </Button>
      </DialogFooter>
    </form>
  );
};

const Field = ({ label, children }: { label: string; children: (id: string) => ReactNode }) => {
  const id = useId();
  return (
    <div className='flex flex-col gap-1'>
      <label htmlFor={id} className='font-medium text-xs'>
        {label}
      </label>
      {children(id)}
    </div>
  );
};
