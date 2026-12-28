// Pushes to iPhones through Apple's servers, over HTTP/2, authorized with a
// token signed by an APNs key.

import { createPrivateKey, sign, type KeyObject } from "node:crypto";
import http2 from "node:http2";
import { errorName, log } from "./log.ts";
import type { PushToken } from "./store.ts";

export interface ApnsCredentials {
  /** The .p8 file's text. */
  key: string;
  keyID: string;
  teamID: string;
  /** The bundle IDs of the apps it can push to. */
  topics: string[];
}

export type ApnsHosts = Record<PushToken["environment"], string>;

export const appleHosts: ApnsHosts = {
  sandbox: "https://api.sandbox.push.apple.com",
  production: "https://api.push.apple.com",
};

export interface Notification {
  type: "alert" | "liveactivity";
  priority: 5 | 10;
  /** How long Apple keeps trying to deliver it, in seconds. */
  lifetime: number;
  collapse?: string;
  payload: object;
}

/** `gone`: the token is no good any more. */
export type PushResult = "sent" | "gone" | "failed";

interface Response {
  status: number;
  reason?: string;
}

/** The most bytes Apple takes in a payload. */
const payloadLimit = 4096;
/** Apple refuses a provider token older than an hour, and one made less than 20 minutes after the last. */
const providerTokenAge = 50 * 60_000;
const providerTokenMinimumAge = 20 * 60_000;
const requestTimeout = 15_000;
const idleTimeout = 10 * 60_000;

export class Apns {
  private readonly key: KeyObject;
  private readonly sessions = new Map<string, http2.ClientHttp2Session>();
  private providerToken?: { value: string; made: number };

  constructor(
    private readonly credentials: ApnsCredentials,
    private readonly hosts: ApnsHosts,
    private readonly now: () => number,
  ) {
    try {
      this.key = createPrivateKey(credentials.key);
    } catch {
      throw new Error("APNS_KEY isn't the text of a .p8 key");
    }
    if (this.key.asymmetricKeyDetails?.namedCurve !== "prime256v1") {
      throw new Error("APNS_KEY isn't an APNs key");
    }
  }

  allows(topic: string): boolean {
    return this.credentials.topics.includes(topic);
  }

  async push(token: PushToken, notification: Notification): Promise<PushResult> {
    const body = Buffer.from(JSON.stringify(notification.payload));
    if (body.length > payloadLimit) {
      log.warn("A push is too large", { type: notification.type, bytes: body.length });
      return "failed";
    }
    let response = await this.attempt(token, notification, body);
    if (response === undefined || response.status === 500 || response.status === 503) {
      response = await this.attempt(token, notification, body);
    } else if (response.reason === "ExpiredProviderToken" && this.providerTokenAge() > providerTokenMinimumAge) {
      this.providerToken = undefined;
      response = await this.attempt(token, notification, body);
    }
    if (response?.status === 200) {
      return "sent";
    }
    log.warn("Apple didn't take a push", { type: notification.type, status: response?.status, reason: response?.reason });
    const isGone = response?.status === 410 || response?.reason === "BadDeviceToken" || response?.reason === "DeviceTokenNotForTopic";
    return isGone ? "gone" : "failed";
  }

  close() {
    for (const session of this.sessions.values()) {
      session.destroy();
    }
    this.sessions.clear();
  }

  /** Undefined when there was no answer. */
  private async attempt(token: PushToken, notification: Notification, body: Buffer): Promise<Response | undefined> {
    const session = this.session(this.hosts[token.environment]);
    try {
      return await request(session, this.headers(token, notification), body);
    } catch (error) {
      if (error instanceof ConnectionError) {
        // It may be dead without the system knowing: the next attempt makes
        // another. Any other error is this request's own, and the others on
        // the connection carry on.
        session.destroy();
      }
      log.warn("Couldn't reach Apple", { error: errorName(error) });
      return undefined;
    }
  }

  private headers(token: PushToken, { type, priority, lifetime, collapse }: Notification): http2.OutgoingHttpHeaders {
    return {
      ":method": "POST",
      ":path": `/3/device/${token.token}`,
      authorization: `bearer ${this.authorization()}`,
      "apns-push-type": type,
      "apns-topic": type === "liveactivity" ? `${token.topic}.push-type.liveactivity` : token.topic,
      "apns-priority": String(priority),
      "apns-expiration": String(Math.floor(this.now() / 1000) + lifetime),
      ...(collapse && { "apns-collapse-id": collapse }),
    };
  }

  private session(host: string): http2.ClientHttp2Session {
    const open = this.sessions.get(host);
    if (open && !open.closed && !open.destroyed) {
      return open;
    }
    const session = http2.connect(host);
    const forget = () => {
      if (this.sessions.get(host) === session) {
        this.sessions.delete(host);
      }
    };
    session.on("close", forget);
    session.on("goaway", forget);
    session.on("error", forget);
    session.setTimeout(idleTimeout, () => session.close());
    this.sessions.set(host, session);
    return session;
  }

  private authorization(): string {
    if (!this.providerToken || this.providerTokenAge() > providerTokenAge) {
      const made = this.now();
      const encode = (part: object) => Buffer.from(JSON.stringify(part)).toString("base64url");
      const input = `${encode({ alg: "ES256", kid: this.credentials.keyID })}.${encode({
        iss: this.credentials.teamID,
        iat: Math.floor(made / 1000),
      })}`;
      const signature = sign("sha256", Buffer.from(input), { key: this.key, dsaEncoding: "ieee-p1363" });
      this.providerToken = { value: `${input}.${signature.toString("base64url")}`, made };
    }
    return this.providerToken.value;
  }

  private providerTokenAge(): number {
    return this.now() - (this.providerToken?.made ?? 0);
  }
}

/** The connection failed, or doesn't answer. */
class ConnectionError extends Error {
  override name = "ConnectionError";
}

function request(session: http2.ClientHttp2Session, headers: http2.OutgoingHttpHeaders, body: Buffer): Promise<Response> {
  return new Promise((resolve, reject) => {
    const stream = session.request(headers);
    const timer = setTimeout(() => {
      fail(new ConnectionError("timeout"));
      stream.close(http2.constants.NGHTTP2_CANCEL);
    }, requestTimeout);
    const fail = (error: Error) => {
      clearTimeout(timer);
      reject(error);
    };
    const connectionFailed = () => fail(new ConnectionError("error"));
    let status = 0;
    let text = "";
    session.once("error", connectionFailed);
    stream.setEncoding("utf8");
    stream.on("response", (response) => (status = Number(response[":status"])));
    stream.on("data", (data: string) => (text += data));
    stream.on("error", fail);
    stream.on("close", () => {
      session.off("error", connectionFailed);
      if (status === 0) {
        fail(new Error("no response"));
        return;
      }
      clearTimeout(timer);
      resolve({ status, reason: reasonIn(text) });
    });
    stream.end(body);
  });
}

function reasonIn(text: string): string | undefined {
  try {
    const { reason } = JSON.parse(text) as { reason?: unknown };
    return typeof reason === "string" ? reason : undefined;
  } catch {
    return undefined;
  }
}
