import { CircleNotchIcon, PlusIcon } from "@phosphor-icons/react";
import { useState } from "react";
import { Button } from "@/components/ui/shadcn/button";
import { Input } from "@/components/ui/shadcn/input";
import type { useProvisionOltp, useSetOltpVisibility } from "@/hooks/api/oltp/useAdminOltp";
import { AdminSectionLabel } from "@/pages/admin/components/AdminSectionLabel";
import { OltpSchemaStrip } from "@/pages/admin/components/OltpSchemaStrip";
import type { OltpConnectionInfo } from "@/services/api/oltp";
import { OltpVisibilityEditor } from "./OltpVisibilityEditor";

/**
 * The writers inside this database, and the box that adds another.
 *
 * **The strip replaced a four-column table.** Schema / Kind / Role / Analytics
 * spent a full-width table on two rows, and its widest column held a role name
 * (`app_bookings_rw_b4473a69`) an operator never needs to read here — the
 * Connect panel beside it hands out the credential, and `oxyc oltp audit` is
 * where you go to check role authority. What is left is what the strip already
 * shows: which schemas exist, and whether analytics can read each one. The
 * chips are read-only; "Edit visibility" opens a checkbox list that confirms
 * before it changes any grant (the chips used to toggle on a click).
 */
export const OltpSchemasTable = ({
  data,
  visibility,
  provision
}: {
  data: OltpConnectionInfo;
  visibility: ReturnType<typeof useSetOltpVisibility>;
  provision: ReturnType<typeof useProvisionOltp>;
}) => {
  const [addWriter, setAddWriter] = useState("");
  const [editing, setEditing] = useState(false);

  return (
    <div className='flex flex-col gap-2' data-testid='admin-org-oltp-schemas'>
      <AdminSectionLabel trailing={String(data.schemas.length)}>Schemas</AdminSectionLabel>

      {data.schemas.length === 0 ? (
        <p className='text-muted-foreground text-xs'>
          No writers yet. Add one below as <code className='font-mono'>app:&lt;slug&gt;</code> or{" "}
          <code className='font-mono'>pipeline:&lt;source&gt;</code>.
        </p>
      ) : editing ? (
        <OltpVisibilityEditor
          schemas={data.schemas}
          visibility={visibility}
          onDone={() => setEditing(false)}
        />
      ) : (
        <>
          <OltpSchemaStrip schemas={data.schemas} testIdPrefix='admin-org-oltp-schema' />
          <p className='flex flex-wrap items-center gap-x-2 text-muted-foreground text-xs'>
            <span>
              Filled means the read-only analyst can read it; <code>app_*</code> is hidden by
              default because live app state may be regulated.
            </span>
            <button
              type='button'
              className='text-foreground underline decoration-muted-foreground/50 underline-offset-2 hover:decoration-foreground'
              onClick={() => setEditing(true)}
              data-testid='admin-org-oltp-visibility-edit'
            >
              Edit visibility
            </button>
          </p>
        </>
      )}

      <div className='flex items-center gap-1.5'>
        <Input
          className='h-7 text-xs'
          placeholder='app:bookings or pipeline:toast'
          value={addWriter}
          onChange={(e) => setAddWriter(e.target.value)}
          data-testid='admin-org-oltp-add-writer'
        />
        <Button
          size='sm'
          variant='outline'
          className='h-7 shrink-0 px-2 text-xs'
          disabled={!addWriter.trim() || provision.isPending}
          onClick={() => {
            provision.mutate([addWriter.trim()]);
            setAddWriter("");
          }}
          data-testid='admin-org-oltp-add-writer-submit'
        >
          {provision.isPending ? (
            <CircleNotchIcon className='size-3 animate-spin' />
          ) : (
            <PlusIcon className='size-3' />
          )}
          Add
        </Button>
      </div>
    </div>
  );
};
