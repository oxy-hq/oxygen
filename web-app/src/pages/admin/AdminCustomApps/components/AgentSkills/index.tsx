import { RobotIcon } from "@phosphor-icons/react";
import { Button } from "@/components/ui/shadcn/button";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/shadcn/popover";
import { AgentSkillsInstall } from "./AgentSkillsInstall";

/**
 * The Oxy skills for a coding agent, one click away in the apps header.
 *
 * Most custom apps are now written by an agent, and an agent without the skills guesses at
 * the app contract: the base path, the function manifest, what a sandbox token may do. The
 * fleet used to lead with a full-width promo strip for this, which every operator scrolled
 * past on a page they open to read the fleet; the quick install now lives where an app is
 * started (New app), and every method stays here.
 */
export const AgentSkillsButton = () => (
  <Popover>
    <PopoverTrigger asChild>
      <Button
        variant='ghost'
        size='sm'
        className='h-7 gap-1 text-xs'
        data-testid='admin-agent-skills-button'
      >
        <RobotIcon className='size-3' aria-hidden />
        Agent skills
      </Button>
    </PopoverTrigger>
    <PopoverContent align='end' className='w-96 p-0'>
      <AgentSkillsInstall />
    </PopoverContent>
  </Popover>
);
