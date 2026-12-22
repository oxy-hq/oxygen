import { useAppFunctions } from "@/hooks/api/customApps/useAppFunctions";
import { takesMail } from "./Mail/mailModel";

/** Whether the build `environment` serves has a function that takes mail. */
export const useTakesMail = (appId: string, environment: string): boolean =>
  takesMail(useAppFunctions(appId, environment).data);
