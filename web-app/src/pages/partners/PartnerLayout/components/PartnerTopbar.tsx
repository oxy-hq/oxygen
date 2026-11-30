import { ArrowUpRightIcon, CaretDownIcon, HouseIcon } from "@phosphor-icons/react";
import { Link } from "react-router-dom";
import {
  Breadcrumb,
  BreadcrumbItem,
  BreadcrumbList,
  BreadcrumbPage,
  BreadcrumbSeparator
} from "@/components/ui/shadcn/breadcrumb";
import { Button } from "@/components/ui/shadcn/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger
} from "@/components/ui/shadcn/dropdown-menu";
import { Separator } from "@/components/ui/shadcn/separator";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/shadcn/tooltip";
import ROUTES from "@/libs/utils/routes";
import { RoleBadge } from "@/pages/admin/components/RoleBadge";
import { usePartnerConsole } from "../../context";
import { PartnerNavSheet } from "./PartnerSidebar";

/**
 * The console header, matching the admin top bar exactly — this is the same kind of
 * operations surface, so it should not invent its own chrome. 48px on the rail's ground,
 * so the rail's head sits level with it; below `md` the rail is the drawer it opens.
 *
 * The **"Go to <partner>"** button on the right is the load-bearing affordance
 * here. A partner is a real organization with its own Oxy — its people build their
 * own dashboards, ask their own questions — and the console is only the part of
 * their day spent on *clients*. Without a way back to their own product, the
 * console reads as the whole product, which is wrong. It is the one bridge between
 * "administering others" and "using Oxy yourself", so it lives in the chrome and
 * follows you across every page.
 *
 * There is deliberately NO equivalent button for a *client* org: a partner is not
 * a member of their clients' orgs, so opening one would resolve to a 403. A door
 * that doesn't open is worse than no door.
 */
export function PartnerTopbar({ title }: { title: string }) {
  const { partners, active, select } = usePartnerConsole();

  return (
    <header className='flex h-12 shrink-0 items-center gap-1 border-border-subtle border-b bg-sidebar px-2'>
      <div className='flex md:hidden'>
        <PartnerNavSheet />
      </div>
      <Tooltip>
        <TooltipTrigger asChild>
          <Button asChild variant='ghost' size='icon' className='size-7 text-muted-foreground'>
            <Link to={ROUTES.ROOT} aria-label='Back to home' data-testid='partner-topbar-home'>
              <HouseIcon className='size-4' />
            </Link>
          </Button>
        </TooltipTrigger>
        <TooltipContent side='bottom'>Back to home</TooltipContent>
      </Tooltip>
      <Separator orientation='vertical' className='mx-1 h-4' />

      <Breadcrumb>
        <BreadcrumbList className='gap-1 sm:gap-1'>
          <BreadcrumbItem className='text-muted-foreground text-xs'>
            {partners.length > 1 ? (
              <DropdownMenu>
                <DropdownMenuTrigger
                  className='flex items-center gap-0.5 hover:text-foreground'
                  data-testid='partner-topbar-switch'
                >
                  {active.name}
                  <CaretDownIcon className='size-3' />
                </DropdownMenuTrigger>
                <DropdownMenuContent align='start'>
                  {partners.map((p) => (
                    <DropdownMenuItem key={p.partner_id} onSelect={() => select(p.partner_id)}>
                      {p.name}
                    </DropdownMenuItem>
                  ))}
                </DropdownMenuContent>
              </DropdownMenu>
            ) : (
              active.name
            )}
          </BreadcrumbItem>
          <BreadcrumbSeparator />
          <BreadcrumbItem>
            <BreadcrumbPage className='font-medium text-xs'>{title}</BreadcrumbPage>
          </BreadcrumbItem>
        </BreadcrumbList>
      </Breadcrumb>

      <div className='ml-auto flex items-center gap-2'>
        {/* What authority am I wielding here? Never leave that implicit. */}
        <RoleBadge kind='partner_operator' />
        <Separator orientation='vertical' className='h-4' />
        <Button asChild variant='outline' size='sm' className='h-7 gap-1 text-xs'>
          <Link to={`/${active.slug}`} data-testid='partner-topbar-go-to-org'>
            Go to {active.name}
            <ArrowUpRightIcon className='size-3.5' />
          </Link>
        </Button>
      </div>
    </header>
  );
}
