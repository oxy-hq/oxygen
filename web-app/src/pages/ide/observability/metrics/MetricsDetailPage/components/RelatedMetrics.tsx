import { HashIcon, SparkleIcon } from "@phosphor-icons/react";
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle
} from "@/components/ui/shadcn/card";
import { cn } from "@/libs/shadcn/utils";
import type { MetricDetailResponse } from "@/services/api/metrics";

interface RelatedMetricsProps {
  detailData: MetricDetailResponse;
  onMetricClick: (name: string) => void;
}

function RelatedMetricChip({ name, onClick }: { name: string; onClick: () => void }) {
  return (
    <button
      onClick={onClick}
      className={cn(
        "px-3 py-1.5 font-medium text-md transition-all",
        "border border-transparent bg-muted/50 hover:border-border-strong hover:bg-muted",
        "group flex min-w-0 items-center gap-1.5"
      )}
    >
      <HashIcon className='h-3 w-3 text-muted-foreground transition-colors group-hover:text-foreground' />
      <span className='truncate'>{name}</span>
    </button>
  );
}

export default function RelatedMetrics({ detailData, onMetricClick }: RelatedMetricsProps) {
  const relatedMetrics = detailData.related_metrics;
  return (
    <Card className='shadow-none'>
      <CardHeader>
        <div className='flex items-center gap-2'>
          <SparkleIcon className='h-5 w-5 text-foreground' />
          <CardTitle>Related Metrics</CardTitle>
        </div>
        <CardDescription>Often queried together</CardDescription>
      </CardHeader>
      <CardContent>
        {relatedMetrics.length > 0 ? (
          <div className='flex flex-wrap gap-2'>
            {relatedMetrics.map((related) => (
              <RelatedMetricChip
                key={related.name}
                name={related.name}
                onClick={() => onMetricClick(related.name)}
              />
            ))}
          </div>
        ) : (
          <p className='text-muted-foreground text-md'>No related metrics found</p>
        )}
      </CardContent>
    </Card>
  );
}
