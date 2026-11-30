import React from "react";
import { Link } from "react-router-dom";
import { TableCell, TableRow } from "@/components/ui/shadcn/table";
import { formatDate } from "@/libs/utils/date";
import type { LogItem } from "@/types/logs";
import LogInfo from "./LogInfo";

interface Props {
  log: LogItem;
}

const LogRow: React.FC<Props> = ({ log }) => {
  const [open, setOpen] = React.useState(false);
  const getFirstQuery = () => {
    if (!log.log?.queries || log.log.queries.length === 0) {
      return "No queries";
    }

    return log.log.queries[0]?.query || "No query content";
  };

  return (
    <>
      <TableRow
        key={log.id}
        onClick={() => setOpen(true)}
        className='cursor-pointer hover:bg-muted'
      >
        <TableCell data-label='Thread' className='whitespace-pre-wrap break-words'>
          <Link
            to={`/threads/${log.thread_id}`}
            onClick={(e) => {
              e.stopPropagation();
            }}
            className='text-info hover:underline'
          >
            {log.thread?.title || "Untitled Thread"}
          </Link>
        </TableCell>
        <TableCell data-label='Prompt' className='whitespace-pre-wrap break-words'>
          {log.prompts || "No prompt provided"}
        </TableCell>
        <TableCell
          data-label='Query'
          className='max-w-[300px] truncate font-mono text-md max-md:max-w-none max-md:whitespace-pre-wrap max-md:break-words'
        >
          {getFirstQuery()}
        </TableCell>
        <TableCell
          data-label='Created'
          className='w-[170px] whitespace-nowrap break-words max-md:w-auto'
        >
          {formatDate(log.created_at)}
        </TableCell>
      </TableRow>
      <LogInfo log={log} open={open} onOpenChange={setOpen} />
    </>
  );
};

export default LogRow;
