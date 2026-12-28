# Espalier's relay

Passes sealed messages between Espalier on a Mac and Espalier on an iPhone,
keeps the last snapshot for an iPhone that's away, and sends pushes. It
can't read any of it. [docs/RELAY.md](../docs/RELAY.md) is the protocol.

It runs on [Bun](https://bun.sh), with its data in SQLite.

## Running it

```bash
bun install
bun run dev      # On http://localhost:8080, with its data in ./data
bun test
bun run check    # Types
```

The Swift client's tests can run against it:

```bash
cd ../Packages/EspalierKit && ESPALIER_RELAY_URL=http://localhost:8080 swift test --filter RelayTests
```

## Environment variables

| Variable | Default | |
|---|---|---|
| `PORT` | 8080 | Railway sets it |
| `DATA_DIR` | `./data`; `/data` in the Docker image | Where the database goes |
| `CLIENT_IP_HEADER` | `X-Real-IP` on Railway | The header the proxy in front puts the client's IP address in. Without one, it's the socket's |
| `APNS_KEY` | | The text of the APNs key's .p8 file; newlines can be `\n` |
| `APNS_KEY_ID` | | The key's ID |
| `APNS_TEAM_ID` | | The Apple developer team's ID |
| `APNS_TOPICS` | `dev.abdeen.espalier.ios,dev.abdeen.espalier.ios.debug` | The bundle IDs it pushes to |

Without the APNs key, everything but pushes works.

Limits, as whole numbers, sizes in bytes:

| Variable | Default | |
|---|---|---|
| `MAX_CHANNELS` | 2000 | Channels in all; each keeps a snapshot of up to 2 MiB |
| `NEW_CHANNELS_PER_IP_HOUR` | 20 | A pairing makes two |
| `FAILURES_PER_IP_HOUR` | 60 | Connections refused for their token or channel |
| `BYTES_PER_SIDE_DAY` | 8 GiB | What a side sends, and the snapshots it gets |
| `MESSAGES_PER_SIDE_MINUTE` | 1200 | |
| `CONNECTIONS_PER_SIDE_MINUTE` | 30 | |
| `PUSHES_PER_CHANNEL_HOUR` | 240 | Pushes past it are dropped |
| `SEND_BUFFER_BYTES` | 40 MiB | What can wait for one slow connection before it's dropped |
| `SEND_BUFFER_TOTAL_BYTES` | 256 MiB | The same, for all of them |

Counts are in memory, so a restart clears them. A channel is deleted after
60 days without a connection, or after a day if no iPhone ever connected to
it or nothing was left on it (a pairing code's).

## Deploying to Railway

Espalier's own relay is at `https://connect.espalier.abdeen.dev`, the
`ESPRelayURL` in the Mac app's Info.plist. Railway builds it from this folder
on `main`, whenever a push changes it.

To run another:

`.railway/railway.ts` describes the project: the service, built from the
Dockerfile, its health check, and its volume at `/data`. Railway no longer
reads a `railway.json` for new services. From this folder:

```bash
bun install
railway login
railway init --name espalier-relay         # Makes the project, and links this folder to it
railway config apply                      # Makes the service and the volume
railway up . --path-as-root --service relay
railway domain --service relay
```

For pushes, set `APNS_KEY`, `APNS_KEY_ID`, and `APNS_TEAM_ID` in the
service's Variables. Keep it at one replica: the two sides of a channel meet
in one process.
