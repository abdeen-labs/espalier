# Espalier Relay

WebSocket and APNs relay server for Espalier on macOS and iOS. It forwards
end-to-end encrypted messages between paired devices, stores the latest
encrypted snapshot for offline viewing, and delivers encrypted push
notifications. It cannot decrypt any payload. See [docs/RELAY.md](../docs/RELAY.md)
for the wire protocol.

Built with TypeScript on [Bun](https://bun.sh), backed by SQLite.

## Development

```bash
bun install
bun run dev      # Starts on http://localhost:8080 using ./data
bun test
bun run check    # TypeScript type check
```

To run the Swift client integration tests against a local relay:

```bash
cd ../Packages/EspalierKit && ESPALIER_RELAY_URL=http://localhost:8080 swift test --filter RelayTests
```

## Configuration

| Variable | Default | Description |
|---|---|---|
| `PORT` | `8080` | HTTP listen port (set automatically on Railway) |
| `DATA_DIR` | `./data` (`/data` in Docker) | Directory for the SQLite database |
| `CLIENT_IP_HEADER` | `X-Real-IP` on Railway | Proxy header containing the client IP address; falls back to the socket address if unset |
| `APNS_KEY` | | Contents of the APNs `.p8` private key (`\n` escapes supported) |
| `APNS_KEY_ID` | | APNs key ID |
| `APNS_TEAM_ID` | | Apple Developer Team ID |
| `APNS_TOPICS` | `dev.abdeen.espalier.ios,dev.abdeen.espalier.ios.debug` | Comma-separated bundle IDs allowed for push registration |

If `APNS_KEY` is omitted, WebSocket relaying and snapshots still work, while
push notifications are disabled.

### Rate and resource limits

All limits are integers; byte limits are in bytes:

| Variable | Default | Description |
|---|---|---|
| `MAX_CHANNELS` | `2000` | Maximum active channels (each may store a snapshot up to 2 MiB) |
| `NEW_CHANNELS_PER_IP_HOUR` | `20` | New channels per client IP per hour (each pairing creates two) |
| `FAILURES_PER_IP_HOUR` | `60` | Auth/channel rejection limit per client IP per hour |
| `BYTES_PER_SIDE_DAY` | `8 GiB` | Daily transfer limit per side (sent messages and delivered snapshots) |
| `MESSAGES_PER_SIDE_MINUTE` | `1200` | Messages per side per minute |
| `CONNECTIONS_PER_SIDE_MINUTE` | `30` | Connections per side per minute |
| `PUSHES_PER_CHANNEL_HOUR` | `240` | APNs pushes per channel per hour (excess pushes are dropped) |
| `SEND_BUFFER_BYTES` | `40 MiB` | Max queued bytes for a single slow connection before dropping it |
| `SEND_BUFFER_TOTAL_BYTES` | `256 MiB` | Max queued bytes across all connections |

Rate-limit counters are stored in memory and reset on restart. Channels are
closed and unpaired after 30 days of inactivity on either side. Unused channels
(such as expired pairing channels where no iPhone connected) are deleted after
24 hours.

## Deploying to Railway

The default relay is hosted at `https://connect.espalier.abdeen.dev` (configured
via `ESPRelayURL` in the Mac app's `Info.plist`) and auto-deploys from `relay/`
on `main`.

To deploy your own instance:

`.railway/railway.ts` defines the Railway service, Dockerfile build, health
check, and `/data` volume. From `relay/`:

```bash
bun install
railway login
railway init --name espalier-relay         # Create the project and link this directory
railway config apply                       # Create the service and persistent volume
railway up . --path-as-root --service relay
railway domain --service relay
```

To enable push notifications, set `APNS_KEY`, `APNS_KEY_ID`, and `APNS_TEAM_ID`
in the service's environment variables. Keep the service at a single replica so
both sides of a channel connect to the same process.
