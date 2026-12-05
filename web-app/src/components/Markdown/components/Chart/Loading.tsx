import { Spinner } from "@/components/ui/shadcn/spinner";

const ChartLoading = () => {
  return (
    <div className='flex h-[400px] w-full flex-col items-center justify-center gap-4 p-4'>
      <Spinner className='size-8 text-muted-foreground' />
      <p className='text-muted-foreground text-md'>Loading chart data...</p>
    </div>
  );
};

export default ChartLoading;
