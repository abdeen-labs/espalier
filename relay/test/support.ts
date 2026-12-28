// What the tests talk to the relay with: clients on real sockets, relays on
// free ports with their data in temporary directories, and a stand-in for
// Apple's servers.

import { afterEach } from "bun:test";
import { generateKeyPairSync, randomBytes, type KeyObject } from "node:crypto";
import { mkdtempSync, rmSync } from "node:fs";
import http2 from "node:http2";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { ApnsCredentials } from "../src/apns.ts";
import { defaultLimits, type Limits } from "../src/config.ts";
import { log } from "../src/log.ts";
import { Relay, type RelayOptions } from "../src/relay.ts";
import type { Side } from "../src/store.ts";

log.quiet();

const cleanups: (() => unknown)[] = [];

/** Runs when the test ends, the last one added first. */
export function defer(cleanup: () => unknown) {
  cleanups.push(cleanup);
}

afterEach(async () => {
  while (cleanups.length > 0) {
    await cleanups.pop()?.();
  }
});

export function temporaryDirectory(): string {
  const directory = mkdtempSync(join(tmpdir(), "espalier-relay-"));
  defer(() => rmSync(directory, { recursive: true, force: true }));
  return directory;
}

export interface TestRelayOptions extends RelayOptions {
  limits?: Partial<Limits>;
  apns?: ApnsCredentials;
  dataDir?: string;
  clientIPHeader?: string;
}

export function startRelay({ limits, apns, dataDir, clientIPHeader, ...options }: TestRelayOptions = {}): Relay {
  const relay = new Relay(
    { port: 0, dataDir: dataDir ?? temporaryDirectory(), clientIPHeader, limits: { ...defaultLimits, ...limits }, apns },
    options,
  );
  defer(() => relay.stop());
  return relay;
}

/** A clock that tests move. */
export class Clock {
  time = Date.now();
  readonly now = () => this.time;

  advance({ days = 0, hours = 0, minutes = 0 }: { days?: number; hours?: number; minutes?: number }) {
    this.time += ((days * 24 + hours) * 60 + minutes) * 60_000;
  }
}

export interface Pair {
  channel: string;
  token: string;
}

export function newPair(): Pair {
  return { channel: randomBytes(16).toString("base64url"), token: randomBytes(32).toString("base64url") };
}

type Message = Record<string, unknown> | Uint8Array;

/** One side's connection. What it receives waits, in order, for `next()`. */
export class Client {
  private readonly socket: WebSocket;
  private readonly received: Message[] = [];
  private readonly readers: { resolve: (message: Message) => void; reject: (error: Error) => void }[] = [];
  /** The code it's closed with. */
  readonly closed: Promise<number>;

  constructor(port: number, side: Side, { channel, token }: { channel: string; token?: string }, headers: Record<string, string> = {}) {
    this.socket = new WebSocket(`ws://127.0.0.1:${port}/v1/channels/${channel}/${side}`, {
      headers: { ...(token !== undefined && { authorization: `Bearer ${token}` }), ...headers },
    });
    this.socket.binaryType = "arraybuffer";
    this.socket.onmessage = ({ data }) => {
      const message = typeof data === "string" ? (JSON.parse(data) as Message) : new Uint8Array(data as ArrayBuffer);
      const reader = this.readers.shift();
      if (reader) {
        reader.resolve(message);
      } else {
        this.received.push(message);
      }
    };
    this.closed = new Promise((resolve) => {
      this.socket.onclose = ({ code }) => {
        resolve(code);
        for (const { reject } of this.readers.splice(0)) {
          reject(new Error(`Closed with ${code}`));
        }
      };
    });
    defer(() => this.socket.close());
  }

  next(): Promise<Message> {
    const message = this.received.shift();
    if (message) {
      return Promise.resolve(message);
    }
    if (this.socket.readyState === WebSocket.CLOSED) {
      return Promise.reject(new Error("Closed"));
    }
    return new Promise((resolve, reject) => this.readers.push({ resolve, reject }));
  }

  send(message: object) {
    this.socket.send(JSON.stringify(message));
  }

  sendText(text: string) {
    this.socket.send(text);
  }

  sendLive(bytes: Uint8Array) {
    this.socket.send(Buffer.concat([new Uint8Array([1]), bytes]));
  }

  sendSnapshot(bytes: Uint8Array) {
    this.socket.send(Buffer.concat([new Uint8Array([2]), bytes]));
  }

  /** Returns once the relay has handled everything sent before. */
  async settle() {
    const answered = new Promise((resolve) => this.socket.addEventListener("pong", resolve, { once: true }));
    this.socket.ping();
    await answered;
  }

  async close() {
    this.socket.close();
    await this.closed;
  }
}

/** Connects a side, and takes its `ready`. */
export async function connect(relay: { port: number }, side: Side, pair: Pair, headers?: Record<string, string>) {
  const client = new Client(relay.port, side, pair, headers);
  const ready = await client.next();
  return { client, ready };
}

/** Both sides of a new channel, connected. */
export async function connectBoth(relay: { port: number }, pair = newPair()) {
  const { client: mac } = await connect(relay, "mac", pair);
  const { client: phone } = await connect(relay, "phone", pair);
  await mac.next(); // That the iPhone connected.
  return { pair, mac, phone };
}

export function frame(kind: 1 | 2, bytes: Uint8Array): Uint8Array {
  return new Uint8Array(Buffer.concat([new Uint8Array([kind]), bytes]));
}

// Apple

export interface Push {
  headers: http2.IncomingHttpHeaders;
  payload: { aps: Record<string, unknown>; sealed?: string };
}

export interface Answer {
  status: number;
  reason?: string;
  /** Ends the request's stream with an error, and answers nothing. */
  isReset?: boolean;
}

/** Takes pushes as Apple does, and answers with `answer`. */
export class FakeApple {
  readonly host: string;
  answer: (push: Push) => Answer | Promise<Answer> = () => ({ status: 200 });
  /** How many connections were made to it. */
  connections = 0;
  private readonly pushes: Push[] = [];
  private readonly readers: ((push: Push) => void)[] = [];

  private constructor(server: http2.Http2Server) {
    this.host = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
  }

  static async start(): Promise<FakeApple> {
    const server = http2.createServer();
    const sessions = new Set<http2.ServerHttp2Session>();
    server.on("session", (session) => {
      sessions.add(session);
      session.on("close", () => sessions.delete(session));
    });
    await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
    const apple = new FakeApple(server);
    server.on("session", () => apple.connections++);
    server.on("stream", (stream: http2.ServerHttp2Stream, headers: http2.IncomingHttpHeaders) => {
      let body = "";
      stream.on("error", () => {}); // What a reset stream has here too.
      stream.setEncoding("utf8");
      stream.on("data", (data: string) => (body += data));
      stream.on("end", async () => {
        const push: Push = { headers, payload: JSON.parse(body) };
        const reader = apple.readers.shift();
        if (reader) {
          reader(push);
        } else {
          apple.pushes.push(push);
        }
        const { status, reason, isReset } = await apple.answer(push);
        if (isReset) {
          stream.close(http2.constants.NGHTTP2_INTERNAL_ERROR);
          return;
        }
        stream.respond({ ":status": status });
        stream.end(reason && JSON.stringify({ reason }));
      });
    });
    defer(() => {
      for (const session of sessions) {
        session.destroy();
      }
      server.close();
    });
    return apple;
  }

  next(): Promise<Push> {
    const push = this.pushes.shift();
    return push ? Promise.resolve(push) : new Promise((resolve) => this.readers.push(resolve));
  }

  /** How many came that weren't read. */
  get unread(): number {
    return this.pushes.length;
  }
}

export function apnsKey(): { publicKey: KeyObject; credentials: ApnsCredentials } {
  const { publicKey, privateKey } = generateKeyPairSync("ec", { namedCurve: "P-256" });
  return {
    publicKey,
    credentials: {
      key: privateKey.export({ type: "pkcs8", format: "pem" }).toString(),
      keyID: "KEY1234567",
      teamID: "TEAM123456",
      topics: ["com.example.app"],
    },
  };
}
