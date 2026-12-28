# Relay Protocol

Espalier for macOS and Espalier for iOS communicate through a lightweight relay
server (`relay/`). All application payloads are end-to-end encrypted by
`EspalierLink` (`Packages/EspalierKit/Sources/EspalierLink`), so the relay only
observes connection metadata, timing, and payload sizes, never repository data or
notification text.

There are no user accounts. Each pairing derives a 16-byte channel ID and a
bearer token from the shared key between the Mac and iPhone. Initial pairing
happens over a temporary channel whose ID is embedded in the QR code and whose
token is derived from the pairing secret; the Mac closes that channel once the
handshake completes.

## Connecting

```
GET /v1/channels/<channel>/<side>      (WebSocket upgrade)
Authorization: Bearer <token>
```

`<channel>` is 22 base64url characters. `<side>` is `mac` or `phone`.

- Connecting as `mac` to an unknown channel creates it and binds the presented
  bearer token (stored as a SHA-256 hash) to that channel.
- Subsequent connections on either side must present the same token.
- Each side allows one active WebSocket connection at a time; a new connection
  replaces the previous one and sends an updated `peer` event to the other side.
- Closed channels cannot be recreated. If the other side reconnects after a
  channel was closed, the relay responds with close code `4010` for 60 days.
- Channels are automatically closed if either side has not connected for 30 days.

Because WebSocket clients cannot inspect HTTP status codes on a failed upgrade,
refused connections are accepted and immediately closed with an application
close code:

| Code | Meaning |
|---|---|
| `4001` | Invalid token for this channel |
| `4004` | Channel does not exist |
| `4009` | Replaced by a newer connection from the same side |
| `4010` | Channel has been closed (unpaired) |
| `4029` | Rate limit exceeded; retry later |

Messages queued before a connection closes are drained first, provided the peer
reads them within 15 seconds.

## Messages

Binary frames carry encrypted payloads prefixed with a 1-byte type tag. The
total frame size limit is 2 MiB (including the prefix byte).

| Byte | Sender | Behavior |
|---|---|---|
| `1` | `mac` or `phone` | Forward to the other side if connected; otherwise drop. |
| `2` | `mac` | Store as the channel's latest snapshot, replacing any previous snapshot. Delivered to `phone` (also prefixed with `2`) on each connection immediately after `ready`. |

Text frames are JSON control messages.

### Client to relay

| `type` | Sender | Fields |
|---|---|---|
| `push-token` | `phone` | `kind` (`alert`, `activity-start`, `activity`), `token` (hex string, or `null` to unregister), `environment` (`sandbox`, `production`), `topic` (app bundle ID) |
| `push-alert` | `mac` | `sealed` (base64), `collapse` |
| `push-activity` | `mac` | `event` (`start`, `update`, `end`), `sealed` (base64) |
| `close-channel` | `mac` or `phone` | Permanently closes the channel, deletes stored state, and disconnects both sides with `4010` |

### Relay to client

| `type` | Recipient | Fields |
|---|---|---|
| `ready` | `mac` or `phone` (first message) | `peer` (boolean, whether the other side is connected), `peerLastSeen` (Unix timestamp in seconds; omitted if never seen or currently connected), `pushKinds` (array of registered push token kinds) |
| `peer` | `mac` or `phone` | `connected` (boolean) |
| `push-kinds` | `mac` | `pushKinds` (array of registered push token kinds) |

## Push Notifications

Push payloads are encrypted by the Mac and decrypted on the iPhone by the
notification service extension or widget extension. They have their own key,
derived from the pairing's, which opens nothing else the Mac sends: iOS blocks
the Keychain while an extension draws a Live Activity, so the app keeps that key
in its app group, out of backups, until it's unpaired. The alert text in the
APNs payload is only a fallback shown if decryption fails:

```json
{
  "aps": {
    "alert": { "title": "Espalier", "body": "Something changed on your Mac." },
    "sound": "default",
    "mutable-content": 1
  },
  "sealed": "<base64>"
}
```

- `collapse` maps to the `apns-collapse-id` header (up to 64 bytes).
- Live Activity updates use `{ "sealed": "<base64>" }` as `content-state`.
  Starting an activity sets `"attributes-type": "WorkActivityAttributes"` and
  `"attributes": {}` on topic `<bundle ID>.push-type.liveactivity`.
- Live Activities are marked stale 30 minutes after the last update and
  dismissed from the Lock Screen 15 minutes after an `end` event.
- `sealed` is capped at 4096 characters (APNs enforces a 4096-byte total payload
  limit). Payloads exceeding size or hourly rate limits are dropped, as are push
  tokens for disallowed bundle IDs.
- If multiple Live Activity `update` pushes queue while waiting on APNs, newer
  updates replace older ones.
- Tokens rejected by APNs as invalid or unregistered are automatically removed,
  and the `activity` token is cleared once an `end` event is sent.
