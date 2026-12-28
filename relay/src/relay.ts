// The relay: takes the two sides' WebSockets, and passes sealed bytes
// between them. docs/RELAY.md is the protocol.

import type { Server, ServerWebSocket } from "bun";
import { createHash, timingSafeEqual } from "node:crypto";
import { Apns, appleHosts, type ApnsHosts, type Notification } from "./apns.ts";
import type { Config } from "./config.ts";
import { addressKey, Limiter } from "./limits.ts";
import { errorName, log, short } from "./log.ts";
import { activityEvents, activityNotification, alertNotification, collapseLimit, sealedLimit, type ActivityEvent } from "./pushes.ts";
import { pushKinds, Store, type PushKind, type Side } from "./store.ts";

const closeCodes = {
  goingAway: 1001,
  internalError: 1011,
  unauthorized: 4001,
  noChannel: 4004,
  replaced: 4009,
  closed: 4010,
  overLimit: 4029,
} as const;

const frameKinds = { live: 1, snapshot: 2 } as const;

/** The most bytes in a message, as RelayConnection has it. */
const maximumMessageSize = 2 * 1024 * 1024;

const minute = 60_000;
const hour = 60 * minute;
const day = 24 * hour;
/** How often connected channels are marked as used, and inactive ones closed. */
const sweepInterval = 10 * minute;
/** How long a pairing lasts without its Mac, or without its iPhone. */
const inactiveLifetime = 30 * day;
/** How long a closed channel's name is kept, for a side that was away. */
const closedLifetime = 60 * day;
const unpairedLifetime = day;
/** The most pushes that wait for one channel. */
const pendingPushLimit = 16;

interface ConnectionData {
  channel: string;
  side: Side;
  /** What its limits count it as. */
  key: string;
  address: string;
  /** Of the token it brought, if it brought one. */
  tokenHash?: Buffer;
}

type Socket = ServerWebSocket<ConnectionData>;

interface Push {
  kind: PushKind;
  /** For a Live Activity. */
  event?: ActivityEvent;
  /** Made as it's sent, as it has the time in it. */
  notification: () => Notification;
}

/** A channel's pushes, which go one at a time, in order. */
interface PushQueue {
  pending: Push[];
  sent: Promise<void>;
}

export interface RelayOptions {
  /** Where pushes go, for tests. */
  apnsHosts?: ApnsHosts;
  /** In milliseconds. */
  now?: () => number;
  /** How long a connection that's being closed has to take what was sent to it, in milliseconds. */
  closeDeadline?: number;
}

export class Relay {
  private readonly config: Config;
  private readonly now: () => number;
  private readonly store: Store;
  private readonly apns?: Apns;
  private readonly server: Server<ConnectionData>;
  private readonly sweeper: Timer;

  /** The connections that were let in. */
  private readonly channels = new Map<string, Partial<Record<Side, Socket>>>();
  /** The connections with bytes waiting. */
  private readonly waiting = new Set<Socket>();
  /** The connections to close once nothing is waiting for them. */
  private readonly closing = new Map<Socket, { code: number; deadline: Timer }>();
  private readonly closeDeadline: number;
  /** The channels with pushes under way. */
  private readonly pushes = new Map<string, PushQueue>();
  private isStopping = false;

  private readonly newChannels: Limiter;
  private readonly failures: Limiter;
  private readonly bytes: Limiter;
  private readonly messages: Limiter;
  private readonly connections: Limiter;
  private readonly pushCounts: Limiter;

  constructor(config: Config, { apnsHosts = appleHosts, now = Date.now, closeDeadline = 15_000 }: RelayOptions = {}) {
    this.config = config;
    this.now = now;
    this.closeDeadline = closeDeadline;
    this.apns = config.apns && new Apns(config.apns, apnsHosts, now);
    this.newChannels = new Limiter(config.limits.newChannelsPerHour, hour, now);
    this.failures = new Limiter(config.limits.failuresPerHour, hour, now);
    this.bytes = new Limiter(config.limits.bytesPerDay, day, now);
    this.messages = new Limiter(config.limits.messagesPerMinute, minute, now);
    this.connections = new Limiter(config.limits.connectionsPerMinute, minute, now);
    this.pushCounts = new Limiter(config.limits.pushesPerHour, hour, now);
    this.store = new Store(config.dataDir);
    this.server = Bun.serve<ConnectionData>({
      port: config.port,
      fetch: (request, server) => this.fetch(request, server),
      websocket: {
        maxPayloadLength: maximumMessageSize,
        // `send` keeps to the relay's own limits before these.
        backpressureLimit: config.limits.sendBuffer + maximumMessageSize,
        closeOnBackpressureLimit: true,
        // In seconds. The apps ping every 25.
        idleTimeout: 90,
        open: (socket) => this.guard(socket, () => this.open(socket)),
        message: (socket, message) => this.guard(socket, () => this.receive(socket, message)),
        drain: (socket) => this.drained(socket),
        close: (socket) => this.closed(socket),
      },
    });
    this.sweeper = setInterval(() => this.sweep(), sweepInterval);
  }

  get port(): number {
    return this.server.port ?? 0;
  }

  /** Closes every connection, so the apps connect again to what comes next, and finishes the pushes under way. */
  async stop() {
    if (this.isStopping) {
      return;
    }
    this.isStopping = true;
    clearInterval(this.sweeper);
    this.touchConnected();
    for (const socket of this.connected()) {
      socket.close(closeCodes.goingAway, "The relay is restarting");
    }
    for (const { deadline } of this.closing.values()) {
      clearTimeout(deadline);
    }
    await Promise.race([Promise.all([...this.pushes.values()].map(({ sent }) => sent)), Bun.sleep(5000)]);
    await Promise.race([this.server.stop(), Bun.sleep(500)]);
    await this.server.stop(true);
    this.apns?.close();
    this.store.close();
  }

  /** Marks connected channels as used, deletes the unpaired, and closes the inactive, which unpairs them. */
  sweep() {
    this.touchConnected();
    const now = this.now();
    const deleted = this.store.deleteUnpaired(now - unpairedLifetime);
    if (deleted > 0) {
      log.info("Deleted unpaired channels", { channels: deleted });
    }
    for (const id of this.store.inactiveChannels(now - inactiveLifetime)) {
      this.closeChannel(id);
    }
    this.store.forgetClosed(now - closedLifetime);
    for (const limiter of [this.newChannels, this.failures, this.bytes, this.messages, this.connections, this.pushCounts]) {
      limiter.prune();
    }
  }

  // HTTP

  private fetch(request: Request, server: Server<ConnectionData>): Response | undefined {
    const { pathname } = new URL(request.url);
    if (pathname === "/health") {
      return this.health();
    }
    const [, channel, side] = pathname.match(/^\/v1\/channels\/([A-Za-z0-9_-]{22})\/(mac|phone)$/) ?? [];
    if (!channel || !side) {
      return new Response("Not found\n", { status: 404 });
    }
    if (this.isStopping) {
      return new Response("Restarting\n", { status: 503 });
    }
    const [, token] = request.headers.get("authorization")?.match(/^Bearer (\S{1,512})$/i) ?? [];
    const header = this.config.clientIPHeader && request.headers.get(this.config.clientIPHeader);
    const data: ConnectionData = {
      channel,
      side: side as Side,
      key: `${channel}/${side}`,
      address: addressKey(header || server.requestIP(request)?.address || ""),
      tokenHash: token ? createHash("sha256").update(token).digest() : undefined,
    };
    if (server.upgrade(request, { data })) {
      return undefined;
    }
    return new Response("This takes a WebSocket\n", { status: 426, headers: { upgrade: "websocket" } });
  }

  private health(): Response {
    if (this.isStopping) {
      return new Response("Restarting\n", { status: 503 });
    }
    try {
      this.store.check();
      return new Response("OK\n");
    } catch (error) {
      log.error("The database can't be read", { error: errorName(error) });
      return new Response("The database can't be read\n", { status: 503 });
    }
  }

  // Connections

  private open(socket: Socket) {
    const { channel: id, side } = socket.data;
    const refusal = this.refusal(socket.data);
    if (refusal) {
      log.info("Refused a connection", { channel: short(id), side, code: refusal });
      socket.close(refusal);
      return;
    }
    const sides = this.channels.get(id) ?? {};
    this.channels.set(id, sides);
    const replaced = sides[side];
    sides[side] = socket;
    if (replaced) {
      this.finish(replaced, closeCodes.replaced);
    }

    this.store.touch(id, side, this.now());
    const peer = sides[otherSide(side)];
    const channel = this.store.channel(id);
    const peerSeen = side === "mac" ? channel?.phoneSeen : channel?.macSeen;
    this.sendNotice(socket, {
      type: "ready",
      peer: peer !== undefined,
      peerLastSeen: peer || !peerSeen ? undefined : Math.floor(peerSeen / 1000),
      pushKinds: this.kinds(id),
    });
    if (side === "phone") {
      const snapshot = this.store.snapshot(id);
      if (snapshot) {
        this.bytes.take(socket.data.key, snapshot.length);
        this.send(socket, snapshot);
      }
    }
    if (peer) {
      this.sendNotice(peer, { type: "peer", connected: true });
    }
  }

  /** Why a connection can't have its channel, making the channel if it's a Mac's new one. */
  private refusal({ channel: id, side, key, address, tokenHash }: ConnectionData): number | undefined {
    if (this.failures.isSpent(address)) {
      return closeCodes.overLimit;
    }
    const fail = (code: number) => {
      this.failures.take(address);
      return code;
    };
    if (!tokenHash) {
      return fail(closeCodes.unauthorized);
    }
    const channel = this.store.channel(id);
    if (channel) {
      if (!timingSafeEqual(channel.tokenHash, tokenHash)) {
        return fail(closeCodes.unauthorized);
      }
      const isWithinLimits = this.connections.take(key) && !this.bytes.isSpent(key) && !this.messages.isSpent(key);
      return isWithinLimits ? undefined : closeCodes.overLimit;
    }
    if (this.store.isClosed(id)) {
      return fail(closeCodes.closed);
    }
    if (side === "phone") {
      return fail(closeCodes.noChannel);
    }
    if (this.store.channelCount() >= this.config.limits.channels) {
      log.warn("There are as many channels as there can be");
      return closeCodes.overLimit;
    }
    if (!this.newChannels.take(address)) {
      return closeCodes.overLimit;
    }
    this.store.createChannel(id, tokenHash, this.now());
    log.info("Made a channel", { channel: short(id) });
    return undefined;
  }

  private closed(socket: Socket) {
    this.waiting.delete(socket);
    clearTimeout(this.closing.get(socket)?.deadline);
    this.closing.delete(socket);
    this.leave(socket);
  }

  /** Takes a connection out of its channel, and tells the other side. */
  private leave(socket: Socket) {
    if (this.isStopping || !this.isConnected(socket)) {
      return;
    }
    const { channel: id, side } = socket.data;
    const sides = this.channels.get(id);
    const peer = sides?.[otherSide(side)];
    if (peer) {
      delete sides?.[side];
    } else {
      this.channels.delete(id);
    }
    this.guard(socket, () => this.store.touch(id, side, this.now()));
    if (peer) {
      this.sendNotice(peer, { type: "peer", connected: false });
    }
  }

  /** Whether it was let in, and nothing has taken its place. */
  private isConnected(socket: Socket): boolean {
    return this.channels.get(socket.data.channel)?.[socket.data.side] === socket;
  }

  private *connected(): Iterable<Socket> {
    for (const sides of this.channels.values()) {
      yield* Object.values(sides);
    }
  }

  private touchConnected() {
    for (const { data } of this.connected()) {
      this.store.touch(data.channel, data.side, this.now());
    }
  }

  /** Runs what handles an event; a failure (a full disk, say) costs that connection only. */
  private guard(socket: Socket, handle: () => void) {
    try {
      handle();
    } catch (error) {
      log.error("Couldn't handle a connection", { channel: short(socket.data.channel), side: socket.data.side, error: errorName(error) });
      this.finish(socket, closeCodes.internalError);
    }
  }

  // Sending

  private sendNotice(socket: Socket, notice: object) {
    this.send(socket, JSON.stringify(notice));
  }

  /** Sends, or disconnects whoever is too slow to take it. */
  private send(socket: Socket, message: string | Uint8Array) {
    const { sendBuffer, sendBufferTotal } = this.config.limits;
    if (socket.getBufferedAmount() + message.length > sendBuffer) {
      this.dropSlow(socket);
      return;
    }
    socket.send(message);
    if (socket.getBufferedAmount() === 0) {
      return;
    }
    this.waiting.add(socket);
    const waiting = [...this.waiting].map((socket) => ({ socket, bytes: socket.getBufferedAmount() }));
    waiting.sort((a, b) => b.bytes - a.bytes);
    let total = waiting.reduce((sum, { bytes }) => sum + bytes, 0);
    for (const { socket, bytes } of waiting) {
      if (total <= sendBufferTotal) {
        break;
      }
      total -= bytes;
      this.dropSlow(socket);
    }
  }

  /**
   * Closes a connection after what was sent to it has gone out, or at the
   * deadline. Bun's own `close` would keep those bytes in memory for as long
   * as the other end takes, uncounted, with no way to cut it short.
   */
  private finish(socket: Socket, code: number) {
    if (socket.getBufferedAmount() === 0) {
      socket.close(code);
      return;
    }
    const deadline = setTimeout(() => this.dropSlow(socket), this.closeDeadline);
    this.closing.set(socket, { code, deadline });
  }

  private drained(socket: Socket) {
    if (socket.getBufferedAmount() > 0) {
      return;
    }
    this.waiting.delete(socket);
    const closing = this.closing.get(socket);
    if (closing) {
      socket.close(closing.code);
    }
  }

  private dropSlow(socket: Socket) {
    log.warn("Disconnected a slow connection", { channel: short(socket.data.channel), side: socket.data.side });
    // Frees what was waiting at once.
    socket.terminate();
  }

  // Receiving

  private receive(socket: Socket, message: string | Buffer) {
    if (!this.isConnected(socket)) {
      return;
    }
    const { channel, side, key } = socket.data;
    const isWithinLimits = this.messages.take(key) && this.bytes.take(key, Buffer.byteLength(message));
    if (!isWithinLimits) {
      log.warn("A connection is over its limits", { channel: short(channel), side });
      this.leave(socket);
      this.finish(socket, closeCodes.overLimit);
      return;
    }
    if (typeof message === "string") {
      this.receiveCommand(socket, message);
      return;
    }
    if (message[0] === frameKinds.live) {
      const peer = this.channels.get(channel)?.[otherSide(side)];
      if (peer) {
        this.send(peer, message);
      }
    } else if (message[0] === frameKinds.snapshot && side === "mac") {
      this.store.keepSnapshot(channel, message);
    }
  }

  /** Does what a text message asks; one that makes no sense, or is the other side's to send, is ignored. */
  private receiveCommand({ data: { channel, side } }: Socket, text: string) {
    const command = parseObject(text);
    if (command?.type === "close-channel") {
      this.closeChannel(channel);
    } else if (command?.type === "push-token" && side === "phone") {
      this.setPushToken(channel, command);
    } else if (command?.type === "push-alert" && side === "mac") {
      const { sealed, collapse } = command;
      if (isSealed(sealed) && typeof collapse === "string" && Buffer.byteLength(collapse) <= collapseLimit) {
        this.push(channel, { kind: "alert", notification: () => alertNotification(sealed, collapse) });
      } else {
        log.warn("Refused a push that isn't right, or is too large", { channel: short(channel), kind: "alert" });
      }
    } else if (command?.type === "push-activity" && side === "mac") {
      const { sealed, event } = command;
      if (isSealed(sealed) && isActivityEvent(event)) {
        this.push(channel, {
          kind: event === "start" ? "activity-start" : "activity",
          event,
          notification: () => activityNotification(event, sealed, Math.floor(this.now() / 1000)),
        });
      } else {
        log.warn("Refused a push that isn't right, or is too large", { channel: short(channel), kind: "activity" });
      }
    }
  }

  private closeChannel(id: string) {
    this.store.closeChannel(id, this.now());
    const sides = Object.values(this.channels.get(id) ?? {});
    this.channels.delete(id);
    for (const socket of sides) {
      this.finish(socket, closeCodes.closed);
    }
    log.info("Closed a channel", { channel: short(id) });
  }

  // Pushes

  /** What can be pushed to a channel's iPhone. */
  private kinds(channel: string): PushKind[] {
    const { apns } = this;
    return apns
      ? this.store
          .pushTokens(channel)
          .filter(({ topic }) => apns.allows(topic))
          .map(({ kind }) => kind)
      : [];
  }

  /** Makes a change to a channel's push tokens, and tells the Mac if that changes what can be pushed. */
  private changePushTokens(channel: string, change: () => void) {
    const before = this.kinds(channel).join();
    change();
    const kinds = this.kinds(channel);
    const mac = this.channels.get(channel)?.mac;
    if (mac && kinds.join() !== before) {
      this.sendNotice(mac, { type: "push-kinds", pushKinds: kinds });
    }
  }

  private setPushToken(channel: string, { kind, token, environment, topic }: Record<string, unknown>) {
    if (!isPushKind(kind)) {
      return;
    }
    if (token === null || token === undefined) {
      this.changePushTokens(channel, () => this.store.deletePushToken(channel, kind));
      return;
    }
    if (
      typeof token !== "string" ||
      !/^(?:[0-9a-f]{2}){1,512}$/i.test(token) ||
      (environment !== "sandbox" && environment !== "production") ||
      typeof topic !== "string" ||
      topic.length > 200
    ) {
      return;
    }
    if (this.apns && !this.apns.allows(topic)) {
      log.warn("A push token is for an app that APNS_TOPICS doesn't have", { channel: short(channel) });
      return;
    }
    this.changePushTokens(channel, () => this.store.setPushToken(channel, { kind, token, environment, topic }));
  }

  /** Pushes after the channel's pushes before it. */
  private push(channel: string, push: Push) {
    if (!this.kinds(channel).includes(push.kind)) {
      return;
    }
    if (!this.pushCounts.take(channel)) {
      log.warn("Dropped a push over the limit", { channel: short(channel), kind: push.kind });
      return;
    }
    const queue = this.pushes.get(channel);
    if (!queue) {
      const queue: PushQueue = { pending: [push], sent: Promise.resolve() };
      this.pushes.set(channel, queue);
      queue.sent = this.sendPushes(channel, queue);
      return;
    }
    const lastActivity = queue.pending.findLastIndex(({ event }) => event !== undefined);
    if (push.event === "update" && queue.pending[lastActivity]?.event === "update") {
      // The newer update is all there is to show.
      queue.pending[lastActivity] = push;
    } else if (queue.pending.length < pendingPushLimit) {
      queue.pending.push(push);
    } else {
      log.warn("Dropped a push, as too many are waiting", { channel: short(channel), kind: push.kind });
    }
  }

  private async sendPushes(channel: string, queue: PushQueue) {
    for (let push = queue.pending.shift(); push; push = queue.pending.shift()) {
      try {
        await this.sendPush(channel, push);
      } catch (error) {
        log.error("Couldn't push", { channel: short(channel), kind: push.kind, error: errorName(error) });
      }
    }
    this.pushes.delete(channel);
  }

  private async sendPush(channel: string, { kind, event, notification }: Push) {
    // As it is now: it can have changed while the push waited.
    const token = this.store.pushToken(channel, kind);
    if (!token || !this.apns?.allows(token.topic)) {
      return;
    }
    const result = await this.apns.push(token, notification());
    // After an activity's end, nothing is running for its token to update.
    if (result === "gone" || (result === "sent" && event === "end")) {
      this.changePushTokens(channel, () => this.store.deletePushToken(channel, kind, token.token));
    }
  }
}

function otherSide(side: Side): Side {
  return side === "mac" ? "phone" : "mac";
}

function parseObject(text: string): Record<string, unknown> | undefined {
  try {
    const value: unknown = JSON.parse(text);
    return typeof value === "object" && value !== null ? (value as Record<string, unknown>) : undefined;
  } catch {
    return undefined;
  }
}

/** Whether it's base64 that a push has room for. */
function isSealed(value: unknown): value is string {
  return typeof value === "string" && value.length <= sealedLimit && /^[A-Za-z0-9+/]+={0,2}$/.test(value);
}

function isPushKind(value: unknown): value is PushKind {
  return pushKinds.some((kind) => kind === value);
}

function isActivityEvent(value: unknown): value is ActivityEvent {
  return activityEvents.some((event) => event === value);
}
