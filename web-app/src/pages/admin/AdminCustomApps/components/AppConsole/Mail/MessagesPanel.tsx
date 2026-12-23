import { useState } from "react";
import { useDebounced } from "@/pages/admin/AdminExplorer/useDebounced";
import { ConsolePanel } from "../../ConsolePanel";
import type { Scope } from "../pages/layout";
import { MessageSheet } from "./Message";
import { MessageFilters } from "./MessageFilters";
import { MessageList } from "./MessageList";
import { useMailView } from "./useMailView";

/** Every message the app was sent, newest first, and the one that is open. */
export const MessagesPanel = ({
  appId,
  environment,
  receiver,
  scope
}: {
  appId: string;
  environment: string;
  receiver: string | null;
  scope: Scope;
}) => {
  const { state, setState, messageId, openMessage, closeMessage } = useMailView();
  const [search, setSearch] = useState("");
  const q = useDebounced(search.trim());
  return (
    <ConsolePanel id='mail-messages' title='Messages' scope={scope}>
      <MessageFilters state={state} onState={setState} search={search} onSearch={setSearch} />
      {/* Keyed, so what was ticked in one list is never acted on from another. */}
      <MessageList
        key={`${environment} ${state ?? ""} ${q}`}
        appId={appId}
        environment={environment}
        search={{ state, q: q || undefined }}
        onOpen={openMessage}
      />
      <MessageSheet
        appId={appId}
        environment={environment}
        receiver={receiver}
        messageId={messageId}
        onClose={closeMessage}
      />
    </ConsolePanel>
  );
};
