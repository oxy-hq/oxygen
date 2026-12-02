import { CaretDownIcon } from "@phosphor-icons/react";
import type React from "react";
import {
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger
} from "@/components/ui/shadcn/collapsible";
import SearchGraph from "./SearchGraph";

/** The search drawn as a path to the pick, collapsed until asked for. */
export default function SearchGraphSection(props: React.ComponentProps<typeof SearchGraph>) {
  return (
    <Collapsible className='mb-3 rounded-md border' data-testid='decision-search-graph-section'>
      <CollapsibleTrigger className='group flex w-full items-center justify-between gap-2 px-3 py-2 text-left text-sm hover:bg-muted/40'>
        <span>
          <span className='font-medium'>Graph</span>{" "}
          <span className='text-muted-foreground'>the rounds drawn as a path to the pick</span>
        </span>
        <CaretDownIcon
          aria-hidden
          className='size-4 text-muted-foreground transition-transform group-data-[state=open]:rotate-180'
        />
      </CollapsibleTrigger>
      <CollapsibleContent className='border-t p-3'>
        <SearchGraph {...props} />
        <p className='mt-1 text-muted-foreground text-xs'>
          Hover a candidate to follow it through the rounds; click one to open it.
        </p>
      </CollapsibleContent>
    </Collapsible>
  );
}
