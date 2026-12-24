import { useMutation } from "@tanstack/react-query";
import { LOCAL_WORKSPACE_ID } from "@/libs/utils/constants";
import { AirhouseService } from "@/services/api";

/**
 * Mint the caller's own short-lived Airhouse credential. A mutation, never a
 * query: each call makes a new credential, and its password is shown once.
 */
const useMintAirhouseToken = (workspaceId: string | undefined) =>
  useMutation({
    mutationFn: () => AirhouseService.mintToken(workspaceId ?? LOCAL_WORKSPACE_ID)
  });

export default useMintAirhouseToken;
