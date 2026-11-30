import {
  CloudIcon,
  CylinderIcon,
  DatabaseIcon,
  HardDriveIcon,
  LightningIcon,
  SnowflakeIcon
} from "@phosphor-icons/react";
import type React from "react";
import type { DatabaseInfo as Database } from "@/types/database";

const getDatabaseIcon = (dialect: string) => {
  const iconProps = "h-4 w-4 text-muted-foreground flex-shrink-0";

  switch (dialect.toLowerCase()) {
    case "bigquery":
      return <CloudIcon className={iconProps} />;
    case "postgres":
    case "postgresql":
      return <CylinderIcon className={iconProps} />;
    case "mysql":
      return <HardDriveIcon className={iconProps} />;
    case "snowflake":
      return <SnowflakeIcon className={iconProps} />;
    case "clickhouse":
      return <LightningIcon className={iconProps} />;
    default:
      return <DatabaseIcon className={iconProps} />;
  }
};

interface DatabaseInfoDisplayProps {
  database: Database;
}

export const DatabaseInfo: React.FC<DatabaseInfoDisplayProps> = ({ database }) => (
  <div className='flex items-center gap-2'>
    {getDatabaseIcon(database.dialect)}
    <div className='truncate'>{database.name}</div>
  </div>
);

interface DatasetInfoDisplayProps {
  datasets: Record<string, unknown> | null;
}

export const DatasetInfo: React.FC<DatasetInfoDisplayProps> = ({ datasets }) => {
  // `null` means the instance that answered has no view of the sync directory.
  // Saying "No specific datasets configured" there states something about the
  // customer's setup that nobody checked.
  if (datasets === null) {
    return (
      <div className='flex items-center gap-2'>
        <div className='min-w-0 text-muted-foreground'>Not available on this instance</div>
      </div>
    );
  }

  const datasetKeys = Object.keys(datasets);
  const datasetCount = datasetKeys.length;

  return (
    <div className='flex items-center gap-2'>
      <div className='min-w-0'>
        {datasetCount > 0 ? (
          <div className='truncate'>
            {datasetKeys.slice(0, 2).join(", ")}
            {datasetCount > 2 && ` +${datasetCount - 2} more`}
          </div>
        ) : (
          <div className='text-muted-foreground'>No specific datasets configured</div>
        )}
      </div>
    </div>
  );
};
