import { SparkleIcon } from "@phosphor-icons/react";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/shadcn/card";
import { Spinner } from "@/components/ui/shadcn/spinner";

interface InsightsCardProps {
  mostPopular: string | null;
  mostPopularCount: number;
  totalUsage: number;
  agentPercentage: number;
  isLoading: boolean;
}

export default function InsightsCard({
  mostPopular,
  mostPopularCount,
  totalUsage,
  agentPercentage,
  isLoading
}: InsightsCardProps) {
  const popularPercentage =
    mostPopularCount && totalUsage > 0 ? Math.round((mostPopularCount / totalUsage) * 100) : 0;

  return (
    <Card className='border-status-info-line bg-status-info-bg shadow-none'>
      <CardHeader className='pb-2'>
        <CardTitle className='flex items-center gap-2 text-base'>
          <SparkleIcon className='h-4 w-4 text-status-info' />
          Insights
        </CardTitle>
      </CardHeader>
      <CardContent className='space-y-2 text-md'>
        {isLoading ? (
          <div className='flex items-center justify-center py-4'>
            <Spinner className='size-6 text-muted-foreground' />
          </div>
        ) : (
          <>
            {mostPopular && (
              <p className='text-muted-foreground'>
                <span className='font-medium text-foreground'>{mostPopular}</span> is your most
                queried metric, appearing in {popularPercentage}% of all analytics requests.
              </p>
            )}
            <p className='text-muted-foreground'>
              {agentPercentage > 50
                ? "Agent is the primary access method, suggesting strong adoption of conversational analytics."
                : "Automations and tasks are frequently used to access metrics programmatically."}
            </p>
          </>
        )}
      </CardContent>
    </Card>
  );
}
