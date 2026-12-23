import type {
  HeldMail,
  MailAllow,
  MailAnswer,
  MailCounts,
  MailInfo,
  MailMessageDetail,
  MailPageOfMessages,
  MailSearch,
  MailSender,
  MailSenderCheck
} from "@/types/appMail";
import { apiClient } from "./axios";
import { environmentParams } from "./customApps";

const mailPath = (id: string) => `/customer-apps/${encodeURIComponent(id)}/mail`;
const messagePath = (id: string, mailId: string) =>
  `${mailPath(id)}/messages/${encodeURIComponent(mailId)}`;
const inEnvironment = (environment: string) => ({ params: environmentParams(environment) });

/** An app's inbound mail, per environment. An address only ever travels in a body. */
export const AppMailService = {
  async info(id: string, environment: string): Promise<MailInfo> {
    const response = await apiClient.get(mailPath(id), inEnvironment(environment));
    return response.data;
  },

  async counts(id: string, environment: string): Promise<MailCounts> {
    const response = await apiClient.get(`${mailPath(id)}/counts`, inEnvironment(environment));
    return response.data;
  },

  /** Deliver a test: `raw` is a whole RFC 822 message. Production refuses it. */
  async sendTest(id: string, environment: string, raw: string): Promise<MailAnswer> {
    const response = await apiClient.post(mailPath(id), raw, {
      ...inEnvironment(environment),
      headers: { "Content-Type": "message/rfc822" }
    });
    return response.data;
  },

  /** Every message, newest first, a page at a time. A read; a POST so that `q` stays out of the URL. */
  async search(
    id: string,
    environment: string,
    search: MailSearch,
    cursor?: string
  ): Promise<MailPageOfMessages> {
    const response = await apiClient.post(
      `${mailPath(id)}/messages/search`,
      { ...search, cursor },
      inEnvironment(environment)
    );
    return response.data;
  },

  /** One message in full. The server records who opened it. */
  async message(id: string, environment: string, mailId: string): Promise<MailMessageDetail> {
    const response = await apiClient.get(messagePath(id, mailId), inEnvironment(environment));
    return response.data;
  },

  async attachment(id: string, environment: string, mailId: string, n: number): Promise<Blob> {
    const response = await apiClient.get(`${messagePath(id, mailId)}/attachments/${n}`, {
      ...inEnvironment(environment),
      responseType: "blob"
    });
    return response.data;
  },

  /** Run the function again with a message it failed on. */
  async runAgain(id: string, environment: string, mailId: string): Promise<MailAnswer> {
    const response = await apiClient.post(
      `${messagePath(id, mailId)}/run`,
      undefined,
      inEnvironment(environment)
    );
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

  /** What to know before allowing `pattern`. Changes nothing. */
  async checkSender(id: string, environment: string, pattern: string): Promise<MailSenderCheck> {
    const response = await apiClient.post(
      `${mailPath(id)}/senders/check`,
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
