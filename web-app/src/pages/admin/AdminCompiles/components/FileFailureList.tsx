import { cn } from "@/libs/shadcn/utils";
import type { CompileFailure } from "@/services/api/compiles";

/**
 * One list of per-file compile outcomes from `error_summary`: the failures that kept a
 * revision from promoting, or the problems that did not (a decision or its paired control
 * file that did not compile — reported, never fatal).
 */
export function FileFailureList({
  title,
  items,
  headingClassName,
  testId
}: {
  title: string;
  items: CompileFailure[];
  headingClassName: string;
  testId: string;
}) {
  if (items.length === 0) return null;
  return (
    <section data-testid={testId}>
      <h3 className={cn("font-medium text-xs", headingClassName)}>
        {title} ({items.length})
      </h3>
      <ul className='mt-2 space-y-2'>
        {items.map((item) => (
          <li key={item.path} className='border border-border p-2'>
            <p className='truncate font-mono text-foreground text-xs' title={item.path}>
              {item.path}
            </p>
            <p className='mt-1 whitespace-pre-wrap break-words text-muted-foreground text-xs'>
              <span className='bg-muted px-1 py-0.5 font-medium'>{item.kind}</span> {item.message}
            </p>
          </li>
        ))}
      </ul>
    </section>
  );
}
