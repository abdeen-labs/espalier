// What the environment says, with defaults. README.md lists the variables.

import type { ApnsCredentials } from "./apns.ts";

export interface Limits {
  /** Channels the relay keeps in all. */
  channels: number;
  /** New channels from one IP address in an hour. */
  newChannelsPerHour: number;
  /** Connections from one IP address refused for their token or channel in an hour. */
  failuresPerHour: number;
  /** Bytes one side of a channel can send in a day, and the snapshots it's sent. */
  bytesPerDay: number;
  /** Messages one side of a channel can send in a minute. */
  messagesPerMinute: number;
  /** Times one side of a channel can connect in a minute. */
  connectionsPerMinute: number;
  /** Pushes for one channel in an hour. */
  pushesPerHour: number;
  /** Bytes that can wait for one slow connection. */
  sendBuffer: number;
  /** Bytes that can wait for all of them. */
  sendBufferTotal: number;
}

export interface Config {
  port: number;
  dataDir: string;
  /** The header the proxy in front puts the client's IP address in. */
  clientIPHeader?: string;
  limits: Limits;
  /** Without it, the relay doesn't push. */
  apns?: ApnsCredentials;
}

const MiB = 1024 * 1024;

export const defaultLimits: Limits = {
  channels: 2000,
  // A pairing makes two, and showing a code that isn't used makes one.
  newChannelsPerHour: 20,
  failuresPerHour: 60,
  bytesPerDay: 8 * 1024 * MiB,
  // The largest message between the apps is 128 pieces.
  messagesPerMinute: 1200,
  connectionsPerMinute: 30,
  pushesPerHour: 240,
  // The largest message, 32 MiB, fits with a snapshot before it.
  sendBuffer: 40 * MiB,
  sendBufferTotal: 256 * MiB,
};

type Environment = Record<string, string | undefined>;

export function readConfig(env: Environment): Config {
  const number = (name: string, fallback: number) => {
    const text = env[name];
    if (!text) {
      return fallback;
    }
    const value = Number(text);
    if (!Number.isSafeInteger(value) || value < 0) {
      throw new Error(`${name} must be a whole number`);
    }
    return value;
  };
  return {
    port: number("PORT", 8080),
    dataDir: env.DATA_DIR || "./data",
    // Railway's edge sets X-Real-IP. Elsewhere a client could send its own.
    clientIPHeader: env.CLIENT_IP_HEADER || (env.RAILWAY_ENVIRONMENT_ID ? "x-real-ip" : undefined),
    limits: {
      channels: number("MAX_CHANNELS", defaultLimits.channels),
      newChannelsPerHour: number("NEW_CHANNELS_PER_IP_HOUR", defaultLimits.newChannelsPerHour),
      failuresPerHour: number("FAILURES_PER_IP_HOUR", defaultLimits.failuresPerHour),
      bytesPerDay: number("BYTES_PER_SIDE_DAY", defaultLimits.bytesPerDay),
      messagesPerMinute: number("MESSAGES_PER_SIDE_MINUTE", defaultLimits.messagesPerMinute),
      connectionsPerMinute: number("CONNECTIONS_PER_SIDE_MINUTE", defaultLimits.connectionsPerMinute),
      pushesPerHour: number("PUSHES_PER_CHANNEL_HOUR", defaultLimits.pushesPerHour),
      sendBuffer: number("SEND_BUFFER_BYTES", defaultLimits.sendBuffer),
      sendBufferTotal: number("SEND_BUFFER_TOTAL_BYTES", defaultLimits.sendBufferTotal),
    },
    apns: readCredentials(env),
  };
}

function readCredentials(env: Environment): ApnsCredentials | undefined {
  const { APNS_KEY: key, APNS_KEY_ID: keyID, APNS_TEAM_ID: teamID } = env;
  if (!key && !keyID && !teamID) {
    return undefined;
  }
  if (!key || !keyID || !teamID) {
    throw new Error("Pushing needs APNS_KEY, APNS_KEY_ID, and APNS_TEAM_ID");
  }
  const topics = (env.APNS_TOPICS || "dev.abdeen.espalier.ios,dev.abdeen.espalier.ios.debug")
    .split(",")
    .map((topic) => topic.trim())
    .filter(Boolean);
  return { key: key.replaceAll("\\n", "\n").trim(), keyID, teamID, topics };
}
