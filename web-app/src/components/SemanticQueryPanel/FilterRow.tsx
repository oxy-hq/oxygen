import { XIcon } from "@phosphor-icons/react";
import { Button } from "@/components/ui/shadcn/button";
import { Input } from "@/components/ui/shadcn/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue
} from "@/components/ui/shadcn/select";
import { cn } from "@/libs/shadcn/utils";
import type { SemanticQueryFilter } from "@/services/api/semantic";
import DateRangeSelector from "./DateRangeSelector";
import DateValueInput from "./DateValueInput";

const FILTER_OPERATORS = [
  { label: "=", value: "eq" },
  { label: "!=", value: "neq" },
  { label: ">", value: "gt" },
  { label: ">=", value: "gte" },
  { label: "<", value: "lt" },
  { label: "<=", value: "lte" },
  { label: "IN", value: "in" },
  { label: "NOT IN", value: "not_in" },
  { label: "In Date Range", value: "in_date_range" },
  { label: "Not In Date Range", value: "not_in_date_range" }
];

export interface FilterDimension {
  /** Display name */
  name: string;
  /** Full qualified name used as the filter field value */
  fullName: string;
  /** Data type for input validation and operator filtering */
  type?: string;
}

interface FilterRowProps {
  filter: SemanticQueryFilter;
  availableDimensions: FilterDimension[];
  onUpdate: (updates: SemanticQueryFilter) => void;
  onRemove: () => void;
}

const FilterRow = ({ filter, availableDimensions, onUpdate, onRemove }: FilterRowProps) => {
  const selectedDimension = availableDimensions.find((d) => d.fullName === filter.field);
  const isTimeDimension =
    selectedDimension?.type === "date" || selectedDimension?.type === "datetime";
  const dimensionType = selectedDimension?.type || "string";

  const availableOperators = FILTER_OPERATORS.filter((op) => {
    if (["in_date_range", "not_in_date_range"].includes(op.value)) {
      return isTimeDimension;
    }
    return true;
  });

  const validateValue = (value: string, type: string): boolean => {
    if (!value || value.trim() === "") return true;
    switch (type) {
      case "number":
        return !Number.isNaN(Number(value));
      case "date":
      case "datetime": {
        const date = new Date(value);
        return !Number.isNaN(date.getTime());
      }
      case "boolean":
        return ["true", "false", "1", "0"].includes(value.toLowerCase());
      default:
        return true;
    }
  };

  const getInputType = (type: string): string => {
    switch (type) {
      case "number":
        return "number";
      case "date":
        return "date";
      case "datetime":
        return "datetime-local";
      default:
        return "text";
    }
  };

  const handleFieldChange = (newField: string) => {
    const newDimension = availableDimensions.find((d) => d.fullName === newField);
    const newType = newDimension?.type || "string";
    if (newType !== dimensionType) {
      if (["eq", "neq", "gt", "gte", "lt", "lte"].includes(filter.op)) {
        onUpdate({
          field: newField,
          op: filter.op,
          value: ""
        } as SemanticQueryFilter);
      } else if (["in", "not_in"].includes(filter.op)) {
        onUpdate({
          field: newField,
          op: filter.op,
          values: []
        } as SemanticQueryFilter);
      } else {
        onUpdate({ ...filter, field: newField });
      }
    } else {
      onUpdate({ ...filter, field: newField });
    }
  };

  const handleOperatorChange = (newOp: string) => {
    if (["in", "not_in"].includes(newOp)) {
      onUpdate({
        field: filter.field,
        op: newOp as "in" | "not_in",
        values: "values" in filter ? filter.values : []
      } as SemanticQueryFilter);
    } else if (["in_date_range", "not_in_date_range"].includes(newOp)) {
      const existingFilter = filter as Extract<
        SemanticQueryFilter,
        { op: "in_date_range" | "not_in_date_range" }
      >;
      onUpdate({
        field: filter.field,
        op: newOp as "in_date_range" | "not_in_date_range",
        relative: existingFilter.relative,
        from: existingFilter.from,
        to: existingFilter.to
      } as SemanticQueryFilter);
    } else {
      onUpdate({
        field: filter.field,
        op: newOp as "eq" | "neq" | "gt" | "gte" | "lt" | "lte",
        value: "value" in filter ? filter.value : ""
      } as SemanticQueryFilter);
    }
  };

  const isValueInvalid =
    "value" in filter &&
    filter.value != null &&
    !validateValue(String(filter.value), dimensionType);

  return (
    <div className='flex items-center gap-2'>
      <Select value={filter.field} onValueChange={handleFieldChange}>
        <SelectTrigger className='min-w-0 flex-1'>
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          {availableDimensions.map((dim) => (
            <SelectItem className='cursor-pointer' key={dim.fullName} value={dim.fullName}>
              {dim.name}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>

      <Select value={filter.op} onValueChange={handleOperatorChange}>
        <SelectTrigger className='w-auto shrink-0'>
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          {availableOperators.map((op) => (
            <SelectItem className='cursor-pointer' key={op.value} value={op.value}>
              {op.label}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>

      <div className='flex-1'>
        {["eq", "neq", "gt", "gte", "lt", "lte"].includes(filter.op) &&
          (isTimeDimension ? (
            <DateValueInput
              value={"value" in filter && filter.value != null ? String(filter.value) : undefined}
              onChange={(val) => onUpdate({ ...filter, value: val ?? "" } as SemanticQueryFilter)}
              placeholder='Select date...'
            />
          ) : (
            <Input
              type={getInputType(dimensionType)}
              value={"value" in filter ? String(filter.value ?? "") : ""}
              onChange={(e) => {
                const newValue = e.target.value;
                onUpdate({
                  ...filter,
                  value: dimensionType === "number" && newValue ? Number(newValue) : newValue
                } as SemanticQueryFilter);
              }}
              placeholder='Value'
              aria-invalid={isValueInvalid || undefined}
              className={cn("w-full", isValueInvalid && "border-destructive")}
              title={
                dimensionType === "number"
                  ? "Enter a numeric value"
                  : dimensionType === "boolean"
                    ? "Enter true or false"
                    : "Enter a value"
              }
            />
          ))}
      </div>

      {["in", "not_in"].includes(filter.op) && (
        <Input
          type='text'
          defaultValue={("values" in filter ? filter.values : []).join(", ")}
          onBlur={(e) => {
            const values = e.target.value
              .split(",")
              .map((v) => v.trim())
              .filter(Boolean);
            onUpdate({
              ...filter,
              values: dimensionType === "number" ? values.map((v) => Number(v)) : values
            } as SemanticQueryFilter);
          }}
          placeholder={
            dimensionType === "number"
              ? "1, 2, 3"
              : dimensionType === "date" || dimensionType === "datetime"
                ? "2024-01-01, 2024-12-31"
                : "Value1, Value2, Value3"
          }
          className='flex-1'
          title={
            dimensionType === "number"
              ? "Enter comma-separated numeric values"
              : dimensionType === "date" || dimensionType === "datetime"
                ? "Enter comma-separated date values"
                : "Enter comma-separated values"
          }
        />
      )}

      {["in_date_range", "not_in_date_range"].includes(filter.op) && (
        <DateRangeSelector
          from={"from" in filter ? filter.from : undefined}
          to={"to" in filter ? filter.to : undefined}
          onChange={(updates) => onUpdate({ ...filter, ...updates } as SemanticQueryFilter)}
        />
      )}

      <Button size='icon' variant='ghost' onClick={onRemove}>
        <XIcon />
      </Button>
    </div>
  );
};

export default FilterRow;
