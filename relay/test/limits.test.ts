import { expect, test } from "bun:test";
import { addressKey } from "../src/limits.ts";
import { Client, Clock, connect, connectBoth, frame, newPair, startRelay } from "./support.ts";

const from = (address: string) => ({ "x-real-ip": address });

test("one address can make so many channels in an hour", async () => {
  const clock = new Clock();
  const relay = startRelay({ limits: { newChannelsPerHour: 2 }, clientIPHeader: "x-real-ip", now: clock.now });
  const pair = newPair();
  await connect(relay, "mac", pair, from("192.0.2.1"));
  await connect(relay, "mac", newPair(), from("192.0.2.1"));
  expect(await new Client(relay.port, "mac", newPair(), from("192.0.2.1")).closed).toBe(4029);
  // The channels it has still work, and so do other addresses.
  await connect(relay, "mac", pair, from("192.0.2.1"));
  await connect(relay, "mac", newPair(), from("192.0.2.2"));
  clock.advance({ hours: 1 });
  await connect(relay, "mac", newPair(), from("192.0.2.1"));
});

test("without a proxy, the header isn't believed", async () => {
  const relay = startRelay({ limits: { newChannelsPerHour: 1 } });
  await connect(relay, "mac", newPair(), from("192.0.2.1"));
  expect(await new Client(relay.port, "mac", newPair(), from("192.0.2.2")).closed).toBe(4029);
});

test("one address can fail so many times in an hour", async () => {
  const clock = new Clock();
  const relay = startRelay({ limits: { failuresPerHour: 2 }, clientIPHeader: "x-real-ip", now: clock.now });
  const pair = newPair();
  await connect(relay, "mac", pair, from("192.0.2.1"));
  const guess = () => new Client(relay.port, "phone", { ...pair, token: newPair().token }, from("192.0.2.9")).closed;
  expect(await guess()).toBe(4001);
  expect(await guess()).toBe(4001);
  expect(await guess()).toBe(4029);
  await connect(relay, "phone", pair, from("192.0.2.1"));
  clock.advance({ hours: 1 });
  expect(await guess()).toBe(4001);
});

test("the relay keeps so many channels, and closing one makes room", async () => {
  const relay = startRelay({ limits: { channels: 1 } });
  const { mac } = await connectBoth(relay);
  expect(await new Client(relay.port, "mac", newPair()).closed).toBe(4029);
  mac.send({ type: "close-channel" });
  await mac.closed;
  await connect(relay, "mac", newPair());
});

test("a side over its messages is closed, and can't come back until the minute is over", async () => {
  const clock = new Clock();
  const relay = startRelay({ limits: { messagesPerMinute: 2 }, now: clock.now });
  const { pair, mac, phone } = await connectBoth(relay);
  for (const text of ["1", "2", "3"]) {
    mac.sendLive(Buffer.from(text));
  }
  expect(await mac.closed).toBe(4029);
  expect(await phone.next()).toEqual(frame(1, Buffer.from("1")));
  expect(await phone.next()).toEqual(frame(1, Buffer.from("2")));
  expect(await phone.next()).toEqual({ type: "peer", connected: false });
  expect(await new Client(relay.port, "mac", pair).closed).toBe(4029);
  clock.advance({ minutes: 1 });
  await connect(relay, "mac", pair);
});

test("a side over its bytes is closed for the day, and the iPhone still gets the snapshot", async () => {
  const clock = new Clock();
  const relay = startRelay({ limits: { bytesPerDay: 1000 }, now: clock.now });
  const pair = newPair();
  const { client: mac } = await connect(relay, "mac", pair);
  mac.sendSnapshot(Buffer.alloc(600, 7));
  mac.sendSnapshot(Buffer.alloc(600, 8));
  expect(await mac.closed).toBe(4029);
  expect(await new Client(relay.port, "mac", pair).closed).toBe(4029);
  const { client: phone } = await connect(relay, "phone", pair);
  expect(await phone.next()).toEqual(frame(2, Buffer.alloc(600, 7)));
  clock.advance({ days: 1 });
  await connect(relay, "mac", pair);
});

test("a side can connect so many times in a minute", async () => {
  const clock = new Clock();
  const relay = startRelay({ limits: { connectionsPerMinute: 2 }, now: clock.now });
  const { pair, mac } = await connectBoth(relay);
  const { client: phone } = await connect(relay, "phone", pair);
  await mac.next();
  expect(await new Client(relay.port, "phone", pair).closed).toBe(4029);
  // The connection it has stays.
  mac.sendLive(Buffer.from("still here"));
  expect(await phone.next()).toEqual(frame(1, Buffer.from("still here")));
  clock.advance({ minutes: 1 });
  await connect(relay, "phone", pair);
});

test("an IPv6 address counts as its /64", () => {
  expect(addressKey("2001:db8:0:1:aaaa::1")).toBe(addressKey("2001:0db8::1:0:0:0:2"));
  expect(addressKey("2001:db8:0:1::1")).not.toBe(addressKey("2001:db8:0:2::1"));
  expect(addressKey("::ffff:192.0.2.1")).toBe("192.0.2.1");
  expect(addressKey("::1")).toBe("0:0:0:0");
});

test("unpaired channels are deleted after a day, and paired ones aren't", async () => {
  const clock = new Clock();
  const relay = startRelay({ now: clock.now });

  const unpaired = newPair();
  await (await connect(relay, "mac", unpaired)).client.close();
  // A pairing code's: an iPhone was there, and nothing was kept.
  const code = await connectBoth(relay);
  await code.mac.close();
  await code.phone.close();
  const paired = await connectBoth(relay);
  paired.mac.sendSnapshot(Buffer.from("kept"));
  await paired.mac.close();
  await paired.phone.close();
  // Never paired, but its Mac is connected.
  const open = newPair();
  await connect(relay, "mac", open);

  const refusal = (pair: ReturnType<typeof newPair>) => new Client(relay.port, "phone", pair).closed;
  clock.advance({ days: 1, minutes: 1 });
  relay.sweep();
  expect(await refusal(unpaired)).toBe(4004);
  expect(await refusal(code.pair)).toBe(4004);
  await connect(relay, "phone", open);
  const { client } = await connect(relay, "phone", paired.pair);
  await client.close();
});

test.each(["mac", "phone"] as const)("a pairing ends after 30 days without its %s, for both sides", async (away) => {
  const stays = away === "mac" ? "phone" : "mac";
  const clock = new Clock();
  const relay = startRelay({ now: clock.now });
  const paired = await connectBoth(relay);
  paired.mac.sendSnapshot(Buffer.from("kept"));
  await paired[away].close();

  clock.advance({ days: 29 });
  relay.sweep();
  // Coming back starts the 30 days again.
  await (await connect(relay, away, paired.pair)).client.close();
  clock.advance({ days: 29 });
  relay.sweep();
  await (await connect(relay, away, paired.pair)).client.close();

  clock.advance({ days: 30, minutes: 1 });
  relay.sweep();
  expect(await paired[stays].closed).toBe(4010);
  // The one that was away learns of it, and a Mac can't make it again.
  expect(await new Client(relay.port, away, paired.pair).closed).toBe(4010);
  clock.advance({ days: 60, minutes: 1 });
  relay.sweep();
  expect(await new Client(relay.port, "phone", paired.pair).closed).toBe(4004);
});

test("a pairing both sides stay connected to doesn't end", async () => {
  const clock = new Clock();
  const relay = startRelay({ now: clock.now });
  const { pair } = await connectBoth(relay);
  clock.advance({ days: 90 });
  relay.sweep();
  await connect(relay, "phone", pair);
});
