import { expect, test } from "bun:test";
import { createHash, verify } from "node:crypto";
import { apnsKey, Clock, connect, connectBoth, FakeApple, startRelay, type Client, type Push, type TestRelayOptions } from "./support.ts";

const topic = "com.example.app";
const sealed = Buffer.from("sealed").toString("base64");
const deviceToken = "ab".repeat(32);

async function start(options: TestRelayOptions = {}) {
  const apple = await FakeApple.start();
  const { publicKey, credentials } = apnsKey();
  const relay = startRelay({
    apns: credentials,
    // Only the sandbox answers: a push sent to the other fails.
    apnsHosts: { sandbox: apple.host, production: "http://127.0.0.1:1" },
    ...options,
  });
  return { apple, publicKey, relay, ...(await connectBoth(relay)) };
}

function register(phone: Client, kind: string, token: string | null = deviceToken) {
  phone.send({ type: "push-token", kind, token, environment: "sandbox", topic });
}

test("an alert goes to Apple as the iPhone expects it", async () => {
  const { apple, mac, phone } = await start();
  register(phone, "alert");
  expect(await mac.next()).toEqual({ type: "push-kinds", pushKinds: ["alert"] });
  mac.send({ type: "push-alert", sealed, collapse: "repository-1" });
  const { headers, payload } = await apple.next();
  expect(headers).toMatchObject({
    ":method": "POST",
    ":path": `/3/device/${deviceToken}`,
    "apns-push-type": "alert",
    "apns-topic": topic,
    "apns-priority": "10",
    "apns-collapse-id": "repository-1",
  });
  expect(Number(headers["apns-expiration"])).toBeGreaterThan(Date.now() / 1000);
  expect(payload).toEqual({
    aps: {
      alert: { title: "Espalier", body: "Something changed on your Mac." },
      sound: "default",
      "mutable-content": 1,
    },
    sealed,
  });
});

test("a collapse ID that a header can't carry still collapses", async () => {
  const { apple, mac, phone } = await start();
  register(phone, "alert");
  await mac.next();
  const collapse = "dépôt principal";
  mac.send({ type: "push-alert", sealed, collapse });
  expect((await apple.next()).headers["apns-collapse-id"]).toBe(createHash("sha256").update(collapse).digest("hex"));
});

test("a Live Activity starts, updates, and ends", async () => {
  const { apple, mac, phone } = await start();
  register(phone, "activity-start", "01".repeat(80));
  await mac.next();
  register(phone, "activity", "02".repeat(80));
  expect(await mac.next()).toEqual({ type: "push-kinds", pushKinds: ["activity", "activity-start"] });
  for (const event of ["start", "update", "end"]) {
    mac.send({ type: "push-activity", event, sealed });
  }
  const [started, updated, ended] = [await apple.next(), await apple.next(), await apple.next()];
  for (const { headers, payload } of [started, updated, ended]) {
    expect(headers).toMatchObject({ "apns-push-type": "liveactivity", "apns-topic": `${topic}.push-type.liveactivity` });
    expect(payload.aps["content-state"]).toEqual({ sealed });
    expect(Math.abs((payload.aps.timestamp as number) - Date.now() / 1000)).toBeLessThan(10);
  }
  expect(started.headers[":path"]).toBe(`/3/device/${"01".repeat(80)}`);
  expect(started.payload.aps).toMatchObject({
    event: "start",
    "attributes-type": "WorkActivityAttributes",
    attributes: {},
    alert: { title: expect.any(String), body: expect.any(String) },
  });
  expect(updated.headers[":path"]).toBe(`/3/device/${"02".repeat(80)}`);
  expect(updated.payload.aps).toMatchObject({ event: "update" });
  expect(updated.payload.aps["stale-date"]).toBeGreaterThan(updated.payload.aps.timestamp as number);
  expect(ended.payload.aps).toMatchObject({ event: "end" });
  // It leaves the Lock Screen at once.
  expect(ended.payload.aps["dismissal-date"]).toBeLessThanOrEqual(ended.payload.aps.timestamp as number);
  // The activity is over, and its token with it.
  expect(await mac.next()).toEqual({ type: "push-kinds", pushKinds: ["activity-start"] });
});

test("the authorization is a token signed by the key, kept for under an hour", async () => {
  const clock = new Clock();
  const { apple, publicKey, mac, phone } = await start({ now: clock.now });
  register(phone, "alert");
  await mac.next();
  const authorization = async () => {
    mac.send({ type: "push-alert", sealed, collapse: "" });
    return (await apple.next()).headers.authorization as string;
  };
  const first = await authorization();
  const [header = "", claims = "", signature = ""] = first.replace(/^bearer /, "").split(".");
  const decode = (part: string) => JSON.parse(Buffer.from(part, "base64url").toString());
  expect(decode(header)).toMatchObject({ alg: "ES256", kid: "KEY1234567" });
  expect(decode(claims)).toEqual({ iss: "TEAM123456", iat: Math.floor(clock.time / 1000) });
  const isSigned = verify(
    "sha256",
    Buffer.from(`${header}.${claims}`),
    { key: publicKey, dsaEncoding: "ieee-p1363" },
    Buffer.from(signature, "base64url"),
  );
  expect(isSigned).toBe(true);
  clock.advance({ minutes: 45 });
  expect(await authorization()).toBe(first);
  clock.advance({ minutes: 14 });
  expect(await authorization()).not.toBe(first);
});

test.each([
  { status: 410, reason: "Unregistered" },
  { status: 400, reason: "BadDeviceToken" },
])("a token Apple calls gone is forgotten ($reason)", async (answer) => {
  const { apple, pair, relay, mac, phone } = await start();
  register(phone, "alert");
  await mac.next();
  apple.answer = () => answer;
  mac.send({ type: "push-alert", sealed, collapse: "a" });
  expect(await mac.next()).toEqual({ type: "push-kinds", pushKinds: [] });
  expect((await connect(relay, "phone", pair)).ready).toMatchObject({ pushKinds: [] });
});

test("a token registered while Apple was calling the last one gone is kept", async () => {
  const { apple, mac, phone } = await start();
  register(phone, "alert");
  await mac.next();
  const { promise: gone, resolve: answer } = Promise.withResolvers<{ status: number; reason: string }>();
  apple.answer = () => gone;
  mac.send({ type: "push-alert", sealed, collapse: "a" });
  await apple.next();
  register(phone, "alert", "cd".repeat(32));
  await phone.settle();
  apple.answer = () => ({ status: 200 });
  answer({ status: 410, reason: "Unregistered" });
  mac.send({ type: "push-alert", sealed, collapse: "b" });
  expect((await apple.next()).headers[":path"]).toBe(`/3/device/${"cd".repeat(32)}`);
});

test("a push Apple has trouble with is tried once more", async () => {
  const { apple, mac, phone } = await start();
  register(phone, "alert");
  await mac.next();
  let attempts = 0;
  apple.answer = () => (++attempts === 1 ? { status: 503, reason: "ServiceUnavailable" } : { status: 200 });
  mac.send({ type: "push-alert", sealed, collapse: "a" });
  const [first, second]: Push[] = [await apple.next(), await apple.next()];
  expect(second?.payload).toEqual(first?.payload);
});

test("the iPhone can take a token back", async () => {
  const { apple, mac, phone } = await start();
  register(phone, "alert");
  await mac.next();
  register(phone, "alert", null);
  expect(await mac.next()).toEqual({ type: "push-kinds", pushKinds: [] });
  mac.send({ type: "push-alert", sealed, collapse: "a" });
  await mac.settle();
  expect(apple.unread).toBe(0);
});

test("tokens for other apps, and commands from the wrong side, are ignored", async () => {
  const { apple, mac, phone } = await start();
  phone.send({ type: "push-token", kind: "alert", token: deviceToken, environment: "sandbox", topic: "com.example.other" });
  mac.send({ type: "push-token", kind: "activity", token: deviceToken, environment: "sandbox", topic });
  await mac.settle();
  register(phone, "activity-start");
  expect(await mac.next()).toEqual({ type: "push-kinds", pushKinds: ["activity-start"] });
  phone.send({ type: "push-activity", event: "start", sealed });
  await phone.settle();
  mac.send({ type: "push-activity", event: "start", sealed });
  await apple.next();
  expect(apple.unread).toBe(0);
});

test("pushes over the hour's limit are dropped, and the connection stays", async () => {
  const { apple, mac, phone } = await start({ limits: { pushesPerHour: 1 } });
  register(phone, "alert");
  await mac.next();
  mac.send({ type: "push-alert", sealed, collapse: "a" });
  mac.send({ type: "push-alert", sealed, collapse: "b" });
  expect((await apple.next()).headers["apns-collapse-id"]).toBe("a");
  mac.sendLive(Buffer.from("still here"));
  await phone.next();
  expect(apple.unread).toBe(0);
});

test.each([
  ["what it carries", { sealed: Buffer.alloc(4000).toString("base64"), collapse: "a" }],
  ["its collapse ID", { sealed, collapse: "a".repeat(65) }],
])("a push is refused for %s being too large", async (_, push) => {
  const { apple, mac, phone } = await start();
  register(phone, "alert");
  await mac.next();
  mac.send({ type: "push-alert", ...push });
  mac.send({ type: "push-alert", sealed, collapse: "fits" });
  expect((await apple.next()).headers["apns-collapse-id"]).toBe("fits");
});

test("while pushes wait, a newer update replaces the last, and only so many are kept", async () => {
  const { apple, mac, phone } = await start();
  register(phone, "alert");
  await mac.next();
  register(phone, "activity");
  await mac.next();
  const { promise: gate, resolve: open } = Promise.withResolvers<{ status: number }>();
  apple.answer = () => gate;
  mac.send({ type: "push-alert", sealed, collapse: "first" });
  await apple.next();
  for (const text of ["old", "older", "newest"]) {
    mac.send({ type: "push-activity", event: "update", sealed: Buffer.from(text).toString("base64") });
  }
  for (let index = 0; index < 30; index++) {
    mac.send({ type: "push-alert", sealed, collapse: String(index) });
  }
  await mac.settle();
  open({ status: 200 });
  expect((await apple.next()).payload.aps["content-state"]).toEqual({ sealed: Buffer.from("newest").toString("base64") });
  for (let index = 0; index < 15; index++) {
    expect((await apple.next()).headers["apns-collapse-id"]).toBe(String(index));
  }
  // The rest were dropped: what's next is sent now.
  await mac.settle();
  mac.send({ type: "push-alert", sealed, collapse: "last" });
  expect((await apple.next()).headers["apns-collapse-id"]).toBe("last");
});

test("a request that fails leaves the connection to the others on it", async () => {
  const { apple, relay, mac, phone } = await start();
  const other = await connectBoth(relay);
  for (const { mac: eachMac, phone: eachPhone } of [{ mac, phone }, other]) {
    register(eachPhone, "alert");
    await eachMac.next();
  }
  const { promise: gate, resolve: open } = Promise.withResolvers<{ status: number }>();
  apple.answer = () => gate;
  other.mac.send({ type: "push-alert", sealed, collapse: "waiting" });
  await apple.next();
  let resets = 0;
  apple.answer = () => ({ status: 200, isReset: ++resets <= 2 });
  mac.send({ type: "push-alert", sealed, collapse: "reset" });
  await apple.next();
  await apple.next();
  open({ status: 200 });
  mac.send({ type: "push-alert", sealed, collapse: "after" });
  expect((await apple.next()).headers["apns-collapse-id"]).toBe("after");
  // Had the connection been lost, the waiting push would have been sent again on another.
  other.mac.send({ type: "push-alert", sealed, collapse: "next" });
  expect((await apple.next()).headers["apns-collapse-id"]).toBe("next");
  expect(apple.connections).toBe(1);
});

test("without an APNs key there's nothing to push with", async () => {
  const relay = startRelay();
  const { pair, mac, phone } = await connectBoth(relay);
  register(phone, "alert");
  await phone.settle();
  mac.send({ type: "push-alert", sealed, collapse: "a" });
  await mac.settle();
  expect((await connect(relay, "mac", pair)).ready).toMatchObject({ pushKinds: [] });
});
