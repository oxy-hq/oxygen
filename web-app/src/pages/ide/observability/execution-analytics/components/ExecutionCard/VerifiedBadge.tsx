import { ShieldCheckIcon, SparkleIcon } from "@phosphor-icons/react";

interface VerifiedBadgeProps {
  isVerified: boolean;
}

export default function VerifiedBadge({ isVerified }: VerifiedBadgeProps) {
  if (isVerified) {
    return (
      <span className='inline-flex items-center gap-1.5 rounded-full border border-status-success-line bg-status-success-bg px-2.5 py-1 font-medium text-status-success text-xs'>
        <ShieldCheckIcon className='h-3.5 w-3.5' />
        Verified
      </span>
    );
  }

  return (
    <span className='inline-flex items-center gap-1.5 rounded-full border border-status-warning-line bg-status-warning-bg px-2.5 py-1 font-medium text-status-warning text-xs'>
      <SparkleIcon className='h-3.5 w-3.5' />
      Generated
    </span>
  );
}
