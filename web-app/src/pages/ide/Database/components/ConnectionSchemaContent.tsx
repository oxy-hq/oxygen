import { WarningCircleIcon } from "@phosphor-icons/react";
import type React from "react";
import { SidebarMenuSub } from "@/components/ui/shadcn/sidebar";
import { Spinner } from "@/components/ui/shadcn/spinner";
import type { DatabaseSchema } from "@/types/database";
import { SchemaTableList } from "./SchemaTableList";

interface ConnectionSchemaContentProps {
  databaseName: string;
  dialect: string;
  schema: DatabaseSchema | undefined;
  isLoading: boolean;
  isError: boolean;
  onRefresh: (e: React.MouseEvent) => void;
}

export const ConnectionSchemaContent: React.FC<ConnectionSchemaContentProps> = ({
  databaseName,
  dialect,
  schema,
  isLoading,
  isError,
  onRefresh
}) => {
  if (isLoading) {
    return (
      <SidebarMenuSub className='ml-[15px]'>
        <div className='flex items-center gap-2 px-2 py-2 text-muted-foreground text-xs'>
          <Spinner className='size-2.5' />
          Fetching schema…
        </div>
      </SidebarMenuSub>
    );
  }

  if (isError) {
    return (
      <SidebarMenuSub className='ml-[15px]'>
        <div role='alert' className='flex items-center gap-2 px-2 py-2 text-xs'>
          <WarningCircleIcon className='size-3 shrink-0 text-destructive' />
          <span className='min-w-0 flex-1 truncate text-destructive'>Failed to load schema</span>
          <button type='button' onClick={onRefresh} className='shrink-0 text-link hover:underline'>
            Retry
          </button>
        </div>
      </SidebarMenuSub>
    );
  }

  if (!schema || schema.tables.length === 0) {
    return (
      <SidebarMenuSub className='ml-[15px]'>
        <div className='px-2 py-2 text-muted-foreground text-xs italic'>No tables found</div>
      </SidebarMenuSub>
    );
  }

  return (
    <SidebarMenuSub className='ml-[15px]'>
      <SchemaTableList tables={schema.tables} dialect={dialect} databaseName={databaseName} />
    </SidebarMenuSub>
  );
};
