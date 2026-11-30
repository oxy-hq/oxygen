import { RobotIcon, UserIcon } from "@phosphor-icons/react";

import MessageInfo from "./MessageInfo";

type TokensUsage = {
  inputTokens: number;
  outputTokens: number;
};

interface MessageHeaderProps {
  isHuman: boolean;
  createdAt?: string;
  tokensUsage?: TokensUsage;
}

const MessageHeader = ({ isHuman, createdAt, tokensUsage }: MessageHeaderProps) => {
  return (
    <div className='mb-2 flex items-center gap-2'>
      {isHuman ? <UserIcon className='h-4 w-4' /> : <RobotIcon className='h-4 w-4' />}
      <span className='font-medium text-md'>{isHuman ? "You" : "Agent"}</span>
      <MessageInfo createdAt={createdAt} tokensUsage={tokensUsage} />
    </div>
  );
};

export default MessageHeader;
