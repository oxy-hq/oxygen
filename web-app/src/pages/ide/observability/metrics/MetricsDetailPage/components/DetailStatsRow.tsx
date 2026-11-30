import {
  ChartBarIcon,
  FlowArrowIcon,
  MinusIcon,
  RobotIcon,
  TrendDownIcon,
  TrendUpIcon
} from "@phosphor-icons/react";
import { Card, CardContent } from "@/components/ui/shadcn/card";
import { cn } from "@/libs/shadcn/utils";
import type { MetricDetailResponse } from "@/services/api/metrics";

function TrendIcon({ isPositive, isNegative }: { isPositive?: boolean; isNegative?: boolean }) {
  if (isPositive) {
    return (
      <div className='bg-success/10 p-2'>
        <TrendUpIcon className='h-5 w-5 text-success' />
      </div>
    );
  }
  if (isNegative) {
    return (
      <div className='bg-destructive/10 p-2'>
        <TrendDownIcon className='h-5 w-5 text-destructive' />
      </div>
    );
  }
  return (
    <div className='bg-muted p-2'>
      <MinusIcon className='h-5 w-5 text-muted-foreground' />
    </div>
  );
}

interface DetailStatsRowProps {
  detailData: MetricDetailResponse;
}

export default function DetailStatsRow({ detailData }: DetailStatsRowProps) {
  const totalQueries = detailData.total_queries;
  const trendVsLastPeriod = detailData.trend_vs_last_period;
  const viaAgent = detailData.via_agent;
  const viaAutomation = detailData.via_workflow;

  const trend = trendVsLastPeriod;
  const isPositive = trend?.startsWith("+");
  const isNegative = trend?.startsWith("-");

  return (
    <div className='grid grid-cols-1 gap-4 md:grid-cols-4'>
      <Card className='overflow-hidden shadow-none'>
        <CardContent className='p-4'>
          <div className='flex items-center gap-3'>
            <div className='bg-muted p-2'>
              <ChartBarIcon className='h-5 w-5 text-muted-foreground' />
            </div>
            <div>
              <p className='font-bold text-xl'>{totalQueries.toLocaleString()}</p>
              <p className='text-muted-foreground text-xs'>Total Queries</p>
            </div>
          </div>
        </CardContent>
      </Card>

      <Card className='overflow-hidden shadow-none'>
        <CardContent className='p-4'>
          <div className='flex items-center gap-3'>
            <TrendIcon isPositive={isPositive} isNegative={isNegative} />
            <div>
              <p
                className={cn(
                  "font-bold text-xl",
                  isPositive && "text-success",
                  isNegative && "text-destructive"
                )}
              >
                {trend || "—"}
              </p>
              <p className='text-muted-foreground text-xs'>vs Last Period</p>
            </div>
          </div>
        </CardContent>
      </Card>

      <Card className='overflow-hidden shadow-none'>
        <CardContent className='p-4'>
          <div className='flex items-center gap-3'>
            <div className='bg-info/10 p-2'>
              <RobotIcon className='h-5 w-5 text-info' />
            </div>
            <div>
              <p className='font-bold text-xl'>{viaAgent}</p>
              <p className='text-muted-foreground text-xs'>Via Agent</p>
            </div>
          </div>
        </CardContent>
      </Card>

      <Card className='overflow-hidden shadow-none'>
        <CardContent className='p-4'>
          <div className='flex items-center gap-3'>
            <div className='bg-muted p-2'>
              <FlowArrowIcon className='h-5 w-5 text-muted-foreground' />
            </div>
            <div>
              <p className='font-bold text-xl'>{viaAutomation}</p>
              <p className='text-muted-foreground text-xs'>Via Automation</p>
            </div>
          </div>
        </CardContent>
      </Card>
    </div>
  );
}
