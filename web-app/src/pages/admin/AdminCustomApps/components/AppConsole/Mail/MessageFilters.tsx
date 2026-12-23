import { Input } from "@/components/ui/shadcn/input";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/shadcn/toggle-group";
import type { MailStateFilter } from "@/types/appMail";

const ALL = "all";
const FILTERS: { value: MailStateFilter | typeof ALL; label: string }[] = [
  { value: ALL, label: "All" },
  { value: "held", label: "Held" },
  { value: "failed", label: "Failed" },
  { value: "rejected", label: "Rejected" },
  { value: "delivered", label: "Delivered" }
];

/** One dense row: which messages, and a search over sender and subject. */
export const MessageFilters = ({
  state,
  onState,
  search,
  onSearch
}: {
  state: MailStateFilter | undefined;
  onState: (next: MailStateFilter | undefined) => void;
  search: string;
  onSearch: (next: string) => void;
}) => (
  <div className='mb-2 flex flex-wrap items-center gap-2'>
    <ToggleGroup
      type='single'
      size='sm'
      value={state ?? ALL}
      onValueChange={(next) => {
        if (next) onState(next === ALL ? undefined : (next as MailStateFilter));
      }}
      className='gap-0 border border-border/60 p-0.5'
      aria-label='Which messages'
      data-testid='apps-console-mail-filter'
    >
      {FILTERS.map(({ value, label }) => (
        <ToggleGroupItem
          key={value}
          value={value}
          className='h-6 px-2 text-xs data-[state=on]:bg-muted'
          data-testid={`apps-console-mail-filter-${value}`}
        >
          {label}
        </ToggleGroupItem>
      ))}
    </ToggleGroup>
    <Input
      type='search'
      value={search}
      onChange={(event) => onSearch(event.target.value)}
      aria-label='Search by sender or subject'
      placeholder='Sender or subject'
      autoComplete='off'
      className='h-7 w-48 text-xs'
      data-testid='apps-console-mail-search'
    />
  </div>
);
