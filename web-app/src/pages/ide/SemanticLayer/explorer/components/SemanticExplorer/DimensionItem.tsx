import { CalendarIcon, CaretDownIcon, CaretRightIcon, ClockIcon } from "@phosphor-icons/react";
import { useState } from "react";
import {
  SidebarMenuButton,
  SidebarMenuItem,
  SidebarMenuSub,
  SidebarMenuSubButton,
  SidebarMenuSubItem
} from "@/components/ui/shadcn/sidebar";

const granularityOptions = [
  { value: "value", label: "value (raw)", icon: ClockIcon },
  { value: "year", label: "year", icon: CalendarIcon },
  { value: "quarter", label: "quarter", icon: CalendarIcon },
  { value: "month", label: "month", icon: CalendarIcon },
  { value: "week", label: "week", icon: CalendarIcon },
  { value: "day", label: "day", icon: CalendarIcon },
  { value: "hour", label: "hour", icon: ClockIcon },
  { value: "minute", label: "minute", icon: ClockIcon },
  { value: "second", label: "second", icon: ClockIcon }
];

interface DimensionItemProps {
  name: string;
  fullName: string;
  type: string;
  isSelected: boolean;
  selectedGranularity?: string;
  isTimeDimension: boolean;
  onToggle: () => void;
  onGranularitySelect: (fullName: string, granularity: string) => void;
}

const DimensionItem = ({
  name,
  fullName,
  type,
  isSelected,
  selectedGranularity,
  isTimeDimension,
  onToggle,
  onGranularitySelect
}: DimensionItemProps) => {
  const [isExpanded, setIsExpanded] = useState(false);

  return (
    <SidebarMenuItem>
      <SidebarMenuButton
        onClick={isTimeDimension ? () => setIsExpanded(!isExpanded) : onToggle}
        isActive={isSelected}
        className='text-sidebar-foreground hover:bg-sidebar-accent'
      >
        {isTimeDimension && (isExpanded ? <CaretDownIcon /> : <CaretRightIcon />)}
        <span className='flex min-w-0 flex-1 items-center gap-1.5'>
          <span className='truncate'>{name}</span>
          {selectedGranularity && (
            <span className='shrink-0 text-muted-foreground text-xs'>({selectedGranularity})</span>
          )}
        </span>
        {isTimeDimension && <ClockIcon />}
      </SidebarMenuButton>

      {isTimeDimension && isExpanded && (
        <SidebarMenuSub className='ml-[15px] box-border'>
          {granularityOptions
            .filter((opt) =>
              type === "date" ? !["hour", "minute", "second"].includes(opt.value) : true
            )
            .map((opt) => {
              const Icon = opt.icon;
              const active = selectedGranularity === opt.value;
              return (
                <SidebarMenuSubItem key={opt.value}>
                  <SidebarMenuSubButton
                    onClick={() => onGranularitySelect(fullName, opt.value)}
                    isActive={active}
                  >
                    <Icon />
                    <span>{opt.label}</span>
                  </SidebarMenuSubButton>
                </SidebarMenuSubItem>
              );
            })}
        </SidebarMenuSub>
      )}
    </SidebarMenuItem>
  );
};

export default DimensionItem;
