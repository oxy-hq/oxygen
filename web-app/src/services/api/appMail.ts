import type { HeldMail, MailAllow, MailAnswer, MailInfo, MailSender } from "@/types/appMail";
import { apiClient } from "./axios";
import { environmentParams } from "./customApps";

const mailPath = (id: string) => `/customer-apps/${encodeURIComponent(id)}/mail`;
const inEnvironment = (environment: string) => ({ params: environmentParams(environment) });

/** An app's inbound mail, per environment. An address only ever travels in a body. */
export const AppMailService = {
  async info(id: string, environment: string): Promise<MailInfo> {
    const response = await apiClient.get(mailPath(id), inEnvironment(environment));
    return response.data;
  },

  /** Held messages, newest first. */
  async held(id: string, environment: string): Promise<HeldMail[]> {
    const response = await apiClient.get(`${mailPath(id)}/held`, inEnvironment(environment));
    return response.data;
  },

  async allow(id: string, environment: string, pattern: string): Promise<MailSender[]> {
    const response = await apiClient.post(
      `${mailPath(id)}/senders`,
      { pattern },
      inEnvironment(environment)
    );
    return response.data;
  },

  async removeSender(id: string, environment: string, senderId: string): Promise<void> {
    await apiClient.delete(
      `${mailPath(id)}/senders/${encodeURIComponent(senderId)}`,
      inEnvironment(environment)
    );
  },

  async release(
    id: string,
    environment: string,
    mailId: string,
    allow?: MailAllow
  ): Promise<MailAnswer> {
    const response = await apiClient.post(
      `${mailPath(id)}/held/${encodeURIComponent(mailId)}/release`,
      allow ? { allow } : undefined,
      inEnvironment(environment)
    );
    return response.data;
  },

  async discard(id: string, environment: string, mailId: string): Promise<void> {
    await apiClient.delete(
      `${mailPath(id)}/held/${encodeURIComponent(mailId)}`,
      inEnvironment(environment)
    );
  }
};
