import { describe, expect, test } from "bun:test";
import { randomBytes } from "node:crypto";
import { connect as connectTCP } from "node:net";
import { Client, connect, connectBoth, defer, frame, newPair, startRelay, temporaryDirectory, type Pair } from "./support.ts";

describe("connecting", () => {
  test("a Mac makes a channel, and an iPhone with its token gets in", async () => {
    const relay = startRelay();
    const pair = newPair();
    const { client: mac, ready } = await connect(relay, "mac", pair);
    expect(ready).toEqual({ type: "ready", peer: false, pushKinds: [] });
    const { ready: phoneReady } = await connect(relay, "phone", pair);
    expect(phoneReady).toEqual({ type: "ready", peer: true, pushKinds: [] });
    expect(await mac.next()).toEqual({ type: "peer", connected: true });
  });

  test.each(["mac", "phone"] as const)("the wrong token is refused (%s)", async (side) => {
    const relay = startRelay();
    const pair = newPair();
    await connect(relay, "mac", pair);
    expect(await new Client(relay.port, side, { ...pair, token: newPair().token }).closed).toBe(4001);
    expect(await new Client(relay.port, side, { channel: pair.channel }).closed).toBe(4001);
  });

  test("a Mac without a token makes no channel", async () => {
    const relay = startRelay();
    const pair = newPair();
    expect(await new Client(relay.port, "mac", { channel: pair.channel }).closed).toBe(4001);
    expect(await new Client(relay.port, "phone", pair).closed).toBe(4004);
  });

  test("an iPhone can't make a channel", async () => {
    const relay = startRelay();
    expect(await new Client(relay.port, "phone", newPair()).closed).toBe(4004);
  });

  test("a side that connects again replaces its last connection, which doesn't count as leaving", async () => {
    const relay = startRelay();
    const { pair, mac, phone } = await connectBoth(relay);
    const { client: newPhone } = await connect(relay, "phone", pair);
    expect(await phone.closed).toBe(4009);
    expect(await mac.next()).toEqual({ type: "peer", connected: true });
    mac.sendLive(Buffer.from("hello"));
    expect(await newPhone.next()).toEqual(frame(1, Buffer.from("hello")));
    await newPhone.close();
    expect(await mac.next()).toEqual({ type: "peer", connected: false });
  });

  test("each side learns when the other left", async () => {
    const relay = startRelay();
    const { pair, mac, phone } = await connectBoth(relay);
    const before = Math.floor(Date.now() / 1000);
    await mac.close();
    expect(await phone.next()).toEqual({ type: "peer", connected: false });
    await phone.close();
    const { ready } = await connect(relay, "phone", pair);
    const { peer, peerLastSeen } = ready as { peer: boolean; peerLastSeen: number };
    expect(peer).toBe(false);
    expect(peerLastSeen).toBeGreaterThanOrEqual(before);
    expect(peerLastSeen).toBeLessThanOrEqual(Date.now() / 1000);
  });

  test("HTTP requests that aren't for a channel's WebSocket are turned away", async () => {
    const relay = startRelay();
    const status = async (path: string) => (await fetch(`http://127.0.0.1:${relay.port}${path}`)).status;
    expect(await status("/health")).toBe(200);
    expect(await status("/v1/channels/short/mac")).toBe(404);
    expect(await status(`/v1/channels/${newPair().channel}/watch`)).toBe(404);
    expect(await status(`/v1/channels/${newPair().channel}/mac`)).toBe(426);
  });
});

describe("messages", () => {
  test("live frames go both ways, up to 2 MiB", async () => {
    const relay = startRelay();
    const { mac, phone } = await connectBoth(relay);
    const large = randomBytes(2 * 1024 * 1024 - 1);
    mac.sendLive(large);
    phone.sendLive(Buffer.from("from the iPhone"));
    expect(Buffer.from((await phone.next()) as Uint8Array).equals(Buffer.from(frame(1, large)))).toBe(true);
    expect(await mac.next()).toEqual(frame(1, Buffer.from("from the iPhone")));
  });

  test("a message over 2 MiB costs the connection", async () => {
    const relay = startRelay();
    const { mac, phone } = await connectBoth(relay);
    mac.sendLive(randomBytes(2 * 1024 * 1024));
    await mac.closed;
    expect(await phone.next()).toEqual({ type: "peer", connected: false });
  });

  test("the iPhone gets the last snapshot after ready, each time it connects", async () => {
    const relay = startRelay();
    const pair = newPair();
    const { client: mac } = await connect(relay, "mac", pair);
    mac.sendSnapshot(Buffer.from("first"));
    mac.sendSnapshot(Buffer.from("second"));
    await mac.settle();
    for (const _ of [1, 2]) {
      const { client: phone, ready } = await connect(relay, "phone", pair);
      expect(ready).toMatchObject({ type: "ready" });
      expect(await phone.next()).toEqual(frame(2, Buffer.from("second")));
      await phone.close();
    }
  });

  test("an iPhone can't leave a snapshot, and what makes no sense is ignored", async () => {
    const relay = startRelay();
    const { pair, mac, phone } = await connectBoth(relay);
    phone.sendSnapshot(Buffer.from("not mine to keep"));
    phone.sendText("{");
    phone.sendText("null");
    phone.send({ type: "something-new" });
    phone.sendLive(Buffer.from("still here"));
    expect(await mac.next()).toEqual(frame(1, Buffer.from("still here")));
    const { client } = await connect(relay, "phone", pair);
    mac.sendLive(Buffer.from("no snapshot before this"));
    expect(await client.next()).toEqual(frame(1, Buffer.from("no snapshot before this")));
  });
});

describe("closing a channel", () => {
  test.each(["mac", "phone"] as const)("both sides hear it, and it's gone (%s)", async (side) => {
    const relay = startRelay();
    const { pair, mac, phone } = await connectBoth(relay);
    (side === "mac" ? mac : phone).send({ type: "close-channel" });
    expect(await mac.closed).toBe(4010);
    expect(await phone.closed).toBe(4010);
    expect(await new Client(relay.port, "phone", pair).closed).toBe(4010);
  });

  test("a Mac that was away learns of it rather than making the channel again", async () => {
    const relay = startRelay();
    const { pair, mac, phone } = await connectBoth(relay);
    await mac.close();
    phone.send({ type: "close-channel" });
    await phone.closed;
    expect(await new Client(relay.port, "mac", pair).closed).toBe(4010);
  });

  test("what was sent just before arrives first, even to a reader that's behind", async () => {
    const relay = startRelay();
    const pair = newPair();
    const { client: mac } = await connect(relay, "mac", pair);
    const phone = await SlowReader.connect(relay.port, pair);
    await mac.next();
    const pieces = 24;
    for (let index = 0; index < pieces; index++) {
      mac.sendLive(randomBytes(1024 * 1024));
    }
    mac.sendLive(Buffer.from("welcome"));
    mac.send({ type: "close-channel" });
    expect(await mac.closed).toBe(4010);
    const received = await phone.readAll();
    expect(received.length).toBeGreaterThan(pieces * 1024 * 1024);
    // The last frames: the welcome, then the close with its code.
    const ending = Buffer.concat([Buffer.from([0x82, 8, 1]), Buffer.from("welcome"), closeFrame(4010)]);
    expect(received.subarray(-ending.length)).toEqual(ending);
  });

  test("a reader that never catches up is cut off at the deadline", async () => {
    const relay = startRelay({ closeDeadline: 50 });
    const pair = newPair();
    const { client: mac } = await connect(relay, "mac", pair);
    const phone = await SlowReader.connect(relay.port, pair);
    await mac.next();
    for (let index = 0; index < 24; index++) {
      mac.sendLive(randomBytes(1024 * 1024));
    }
    mac.send({ type: "close-channel" });
    await mac.closed;
    await Bun.sleep(200);
    expect((await phone.readAll()).length).toBeLessThan(24 * 1024 * 1024);
  });
});

test("a connection too slow for its messages is dropped, and the others carry on", async () => {
  const relay = startRelay({ limits: { sendBuffer: 4 * 1024 * 1024 } });
  const pair = newPair();
  const { client: mac } = await connect(relay, "mac", pair);
  await SlowReader.connect(relay.port, pair);
  expect(await mac.next()).toEqual({ type: "peer", connected: true });
  // More than the system's own socket buffers and the relay's limit hold.
  for (let sent = 0; sent < 24; sent++) {
    mac.sendLive(randomBytes(1024 * 1024));
  }
  expect(await mac.next()).toEqual({ type: "peer", connected: false });
  await mac.settle();
  const { client: phone } = await connect(relay, "phone", pair);
  mac.sendLive(Buffer.from("still here"));
  expect(await phone.next()).toEqual(frame(1, Buffer.from("still here")));
});

test("what waits for all connections is bounded too, and the one furthest behind goes", async () => {
  const relay = startRelay({ limits: { sendBufferTotal: 8 * 1024 * 1024 } });
  const slowPair = newPair();
  const { client: slowMac } = await connect(relay, "mac", slowPair);
  await SlowReader.connect(relay.port, slowPair);
  await slowMac.next();
  const { mac, phone } = await connectBoth(relay);
  for (let sent = 0; sent < 24; sent++) {
    slowMac.sendLive(randomBytes(1024 * 1024));
  }
  expect(await slowMac.next()).toEqual({ type: "peer", connected: false });
  mac.sendLive(Buffer.from("unaffected"));
  expect(await phone.next()).toEqual(frame(1, Buffer.from("unaffected")));
});

test("a replaced connection's bytes still count until they've gone out", async () => {
  const relay = startRelay({ limits: { sendBufferTotal: 16 * 1024 * 1024 } });
  const pair = newPair();
  const { client: mac } = await connect(relay, "mac", pair);
  const fill = async (count: number) => {
    for (let index = 0; index < count; index++) {
      mac.sendLive(randomBytes(1024 * 1024));
    }
    await mac.settle();
  };
  const old = await SlowReader.connect(relay.port, pair);
  await mac.next();
  await fill(14);
  const current = await SlowReader.connect(relay.port, pair);
  await mac.next();
  await fill(12);
  // Together they're over, and the one furthest behind went.
  const received = await old.readAll();
  expect(received.length).toBeLessThan(14 * 1024 * 1024);
  mac.send({ type: "close-channel" });
  await mac.closed;
  expect((await current.readAll()).subarray(-4)).toEqual(closeFrame(4010));
});

describe("as a process", () => {
  test("it keeps channels and snapshots across a restart, and logs nothing private", async () => {
    const dataDir = temporaryDirectory();
    const first = await RelayProcess.start(dataDir);
    const { pair, mac, phone } = await connectBoth(first);
    mac.sendSnapshot(Buffer.from("kept"));
    await mac.settle();
    phone.send({ type: "push-token", kind: "alert", token: "ab".repeat(32), environment: "sandbox", topic: "com.example.app" });
    await phone.settle();
    const exit = first.stop();
    expect(await mac.closed).toBe(1001);
    expect(await phone.closed).toBe(1001);
    expect(await exit).toBe(0);

    const second = await RelayProcess.start(dataDir);
    expect(await new Client(second.port, "mac", { ...pair, token: newPair().token }).closed).toBe(4001);
    const { client, ready } = await connect(second, "phone", pair);
    expect(ready).toMatchObject({ peer: false, peerLastSeen: expect.any(Number) });
    expect(await client.next()).toEqual(frame(2, Buffer.from("kept")));
    expect(await second.stop()).toBe(0);

    const output = first.output + second.output;
    expect(output).toContain(pair.channel.slice(0, 5));
    for (const secret of [pair.channel, pair.token, "ab".repeat(32), "127.0.0.1"]) {
      expect(output).not.toContain(secret);
    }
  });
});

/** A close frame, as the relay sends it. */
function closeFrame(code: number): Buffer {
  return Buffer.from([0x88, 2, code >> 8, code & 0xff]);
}

/** An iPhone, over TCP, that reads nothing until `readAll`. */
class SlowReader {
  private readonly chunks: Buffer[] = [];
  private constructor(private readonly socket: ReturnType<typeof connectTCP>) {}

  static async connect(port: number, { channel, token }: Pair): Promise<SlowReader> {
    const socket = connectTCP(port, "127.0.0.1");
    defer(() => socket.destroy());
    socket.on("error", () => {});
    socket.write(
      `GET /v1/channels/${channel}/phone HTTP/1.1\r\nHost: relay\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n` +
        `Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: ${randomBytes(16).toString("base64")}\r\nAuthorization: Bearer ${token}\r\n\r\n`,
    );
    const reader = new SlowReader(socket);
    await new Promise<void>((resolve) => socket.once("data", () => resolve()));
    socket.pause();
    return reader;
  }

  /** Everything until the relay ends the connection. */
  async readAll(): Promise<Buffer> {
    this.socket.on("data", (chunk: Buffer) => this.chunks.push(chunk));
    const ended = new Promise((resolve) => {
      this.socket.once("end", resolve);
      this.socket.once("close", resolve);
    });
    this.socket.resume();
    await ended;
    return Buffer.concat(this.chunks);
  }
}

/** `src/main.ts`, as Railway runs it. */
class RelayProcess {
  output = "";
  port = 0;
  private constructor(private readonly process: Bun.Subprocess<"ignore", "pipe", "inherit">) {}

  static async start(dataDir: string): Promise<RelayProcess> {
    const child = Bun.spawn([process.execPath, "src/main.ts"], {
      cwd: `${import.meta.dir}/..`,
      env: { PATH: process.env.PATH, PORT: "0", DATA_DIR: dataDir },
      stdin: "ignore",
      stdout: "pipe",
    });
    defer(() => child.kill("SIGKILL"));
    const relay = new RelayProcess(child);
    await new Promise<void>((resolve, reject) => {
      void (async () => {
        const decoder = new TextDecoder();
        for await (const chunk of child.stdout) {
          relay.output += decoder.decode(chunk, { stream: true });
          const port = relay.output.match(/"port":(\d+)/)?.[1];
          if (port) {
            relay.port = Number(port);
            resolve();
          }
        }
        reject(new Error("It ended without starting"));
      })();
    });
    return relay;
  }

  async stop(): Promise<number> {
    this.process.kill("SIGTERM");
    return this.process.exited;
  }
}
