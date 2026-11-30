import { CheckIcon, DatabaseIcon, RobotIcon, XIcon } from "@phosphor-icons/react";
import { Badge } from "@/components/ui/shadcn/badge";
import { objectNameFromPath } from "@/libs/utils/objectName";
import type { QueryItem } from "@/types/logs";

const Metadata = ({ queryItem }: { queryItem: QueryItem }) => {
  const database = queryItem.database as string | undefined;
  const isVerified = queryItem.is_verified as boolean | undefined;
  const source = queryItem.source ?? "";

  return (
    <div className='flex items-center justify-between'>
      <div className='flex items-center gap-2'>
        {database && (
          <Badge>
            <DatabaseIcon className='mr-1 h-4 w-4' /> {database}
          </Badge>
        )}

        {source && (
          <Badge variant='outline'>
            <RobotIcon className='mr-1 h-4 w-4' /> {objectNameFromPath(source.toString())}
          </Badge>
        )}
      </div>

      {typeof isVerified === "boolean" && (
        <Badge variant={isVerified ? "default" : "destructive"}>
          {isVerified ? <CheckIcon aria-hidden /> : <XIcon aria-hidden />}
          {isVerified ? "Verified" : "Unverified"}
        </Badge>
      )}
    </div>
  );
};

export default Metadata;
