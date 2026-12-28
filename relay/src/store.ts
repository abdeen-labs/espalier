// What the relay keeps, in SQLite: channels, the last snapshot of each, and
// the tokens to push with. Times are in milliseconds.

import { Database } from "bun:sqlite";
import { mkdirSync } from "node:fs";
import { join } from "node:path";

export type Side = "mac" | "phone";

export const pushKinds = ["alert", "activity-start", "activity"] as const;
export type PushKind = (typeof pushKinds)[number];

export interface PushToken {
  kind: PushKind;
  /** In hexadecimal. */
  token: string;
  environment: "sandbox" | "production";
  /** The app's bundle ID. */
  topic: string;
}

export interface Channel {
  tokenHash: Uint8Array;
  macSeen: number | null;
  phoneSeen: number | null;
}

export class Store {
  private readonly db: Database;

  constructor(dataDir: string) {
    mkdirSync(dataDir, { recursive: true });
    this.db = new Database(join(dataDir, "relay.sqlite"), { create: true, strict: true });
    this.db.run("PRAGMA journal_mode = WAL");
    this.db.run("PRAGMA synchronous = NORMAL");
    this.db.run("PRAGMA foreign_keys = ON");
    this.db.run(`CREATE TABLE IF NOT EXISTS channels (
      id TEXT PRIMARY KEY,
      token_hash BLOB NOT NULL,
      created INTEGER NOT NULL,
      mac_seen INTEGER,
      phone_seen INTEGER
    ) WITHOUT ROWID`);
    this.db.run(`CREATE TABLE IF NOT EXISTS snapshots (
      channel TEXT PRIMARY KEY REFERENCES channels ON DELETE CASCADE,
      frame BLOB NOT NULL
    )`);
    this.db.run(`CREATE TABLE IF NOT EXISTS push_tokens (
      channel TEXT NOT NULL REFERENCES channels ON DELETE CASCADE,
      kind TEXT NOT NULL,
      token TEXT NOT NULL,
      environment TEXT NOT NULL,
      topic TEXT NOT NULL,
      PRIMARY KEY (channel, kind)
    ) WITHOUT ROWID`);
    this.db.run(`CREATE TABLE IF NOT EXISTS closed_channels (
      id TEXT PRIMARY KEY,
      closed INTEGER NOT NULL
    ) WITHOUT ROWID`);
  }

  /** Throws when the database can't be read. */
  check() {
    this.db.query("SELECT 1 FROM channels LIMIT 1").get();
  }

  close() {
    this.db.close();
  }

  // Channels

  channel(id: string): Channel | undefined {
    return (
      this.db
        .query<Channel, [string]>(
          "SELECT token_hash AS tokenHash, mac_seen AS macSeen, phone_seen AS phoneSeen FROM channels WHERE id = ?",
        )
        .get(id) ?? undefined
    );
  }

  channelCount(): number {
    return this.db.query<{ count: number }, []>("SELECT count(*) AS count FROM channels").get()?.count ?? 0;
  }

  createChannel(id: string, tokenHash: Uint8Array, now: number) {
    this.db.query("INSERT INTO channels (id, token_hash, created) VALUES (?, ?, ?)").run(id, tokenHash, now);
  }

  /** Notes that a side is, or just was, connected. */
  touch(id: string, side: Side, now: number) {
    this.db.query(`UPDATE channels SET ${side === "mac" ? "mac_seen" : "phone_seen"} = ? WHERE id = ?`).run(now, id);
  }

  /** Forgets a channel, but for its name, so a side that wasn't connected learns that it was closed. */
  closeChannel(id: string, now: number) {
    this.db.transaction(() => {
      this.db.query("DELETE FROM channels WHERE id = ?").run(id);
      this.db.query("INSERT OR REPLACE INTO closed_channels (id, closed) VALUES (?, ?)").run(id, now);
    })();
  }

  isClosed(id: string): boolean {
    return this.db.query("SELECT 1 FROM closed_channels WHERE id = ?").get(id) !== null;
  }

  /** The channels that one side, or both, hasn't been connected to since `since`. */
  inactiveChannels(since: number): string[] {
    return this.db
      .query<{ id: string }, [number]>(
        "SELECT id FROM channels WHERE min(ifnull(mac_seen, created), ifnull(phone_seen, created)) < ?",
      )
      .all(since)
      .map(({ id }) => id);
  }

  /**
   * Deletes the channels nobody connected to since `since` that no iPhone
   * ever connected to, or that have neither a snapshot nor a push token, as
   * a pairing code's. Returns how many.
   */
  deleteUnpaired(since: number): number {
    return this.db
      .query(
        `DELETE FROM channels WHERE max(created, ifnull(mac_seen, 0), ifnull(phone_seen, 0)) < ? AND (
           phone_seen IS NULL
           OR (id NOT IN (SELECT channel FROM snapshots) AND id NOT IN (SELECT channel FROM push_tokens))
         )`,
      )
      .run(since).changes;
  }

  /** Forgets the names of the channels closed before `before`. */
  forgetClosed(before: number) {
    this.db.query("DELETE FROM closed_channels WHERE closed < ?").run(before);
  }

  // Snapshots

  /** The snapshot, with its frame's first byte. */
  snapshot(channel: string): Uint8Array | undefined {
    return this.db.query<{ frame: Uint8Array }, [string]>("SELECT frame FROM snapshots WHERE channel = ?").get(channel)?.frame;
  }

  keepSnapshot(channel: string, frame: Uint8Array) {
    this.db.query("INSERT OR REPLACE INTO snapshots (channel, frame) VALUES (?, ?)").run(channel, frame);
  }

  // Push tokens

  pushTokens(channel: string): PushToken[] {
    return this.db
      .query<PushToken, [string]>("SELECT kind, token, environment, topic FROM push_tokens WHERE channel = ? ORDER BY kind")
      .all(channel);
  }

  pushToken(channel: string, kind: PushKind): PushToken | undefined {
    return this.pushTokens(channel).find((token) => token.kind === kind);
  }

  setPushToken(channel: string, { kind, token, environment, topic }: PushToken) {
    this.db
      .query("INSERT OR REPLACE INTO push_tokens (channel, kind, token, environment, topic) VALUES (?, ?, ?, ?, ?)")
      .run(channel, kind, token, environment, topic);
  }

  /** Forgets the token for `kind`; with `token`, only if it's still that one. */
  deletePushToken(channel: string, kind: PushKind, token?: string) {
    this.db
      .query("DELETE FROM push_tokens WHERE channel = ?1 AND kind = ?2 AND (?3 IS NULL OR token = ?3)")
      .run(channel, kind, token ?? null);
  }
}
