# The relay

Espalier on a Mac and Espalier on an iPhone talk through a relay, a small
server in `relay/`. Everything they say is encrypted between them
(`Packages/EspalierKit/Sources/EspalierLink`), so the relay sees who's
connected, when, and how much they send, and never what it is. There are no
accounts: a pairing is a channel, 16 bytes, and a token, both made from the
key the two devices share. They pair on another, whose name is in the pairing
code and whose token comes from the code's secret; the Mac closes it once
they have.

## Connecting

    GET /v1/channels/<channel>/<side>      (a WebSocket upgrade)
    Authorization: Bearer <token>

`<channel>` is 22 characters of base64url. `<side>` is `mac` or `phone`.

- A Mac connecting to a channel that doesn't exist makes it, and the token it
  brings is the channel's from then on. The relay keeps the token's SHA-256.
- Anyone else needs that token.
- A side has one connection: a new one replaces the last, and the other side
  gets another `peer`.
- A closed channel can't be made again: a side that was away when it was
  closed gets 4010 when it connects, for 60 days.

A refused connection is accepted and then closed with a code, as a client
can't read an HTTP status off a failed upgrade:

| Code | Why |
|---|---|
| 4001 | The token isn't the channel's |
| 4004 | There's no such channel |
| 4009 | This side connected again |
| 4010 | The channel was closed |
| 4029 | Over a limit; trying again later works |

What was sent to a connection before it's closed arrives first, if the other
end takes it within 15 seconds.

## Messages

Binary messages carry sealed bytes, with a byte before them for what to do:

| Byte | From | |
|---|---|---|
| 1 | either | Pass it to the other side if it's connected, else drop it |
| 2 | Mac | Keep it in place of the last one. The iPhone gets it, as a 2, each time it connects, after `ready` |

Text messages are JSON. A message is up to 2 MiB, counting that byte.

To the relay:

| `type` | From | Fields |
|---|---|---|
| `push-token` | iPhone | `kind` (`alert`, `activity-start`, `activity`), `token` (hex, or null to forget it), `environment` (`sandbox`, `production`), `topic` (the app's bundle ID) |
| `push-alert` | Mac | `sealed` (base64), `collapse` |
| `push-activity` | Mac | `event` (`start`, `update`, `end`), `sealed` (base64) |
| `close-channel` | either | Forgets the channel, and closes both sides with 4010 |

From the relay:

| `type` | To | Fields |
|---|---|---|
| `ready` | either, first | `peer` (whether the other side is connected), `peerLastSeen` (Unix seconds, absent if never or if it's connected), `pushKinds` (the kinds it has a token for) |
| `peer` | either | `connected` |
| `push-kinds` | Mac | `pushKinds` |

## Pushes

The iPhone decrypts what a push carries. A notification's own text is only
what shows if that fails:

    { "aps": { "alert": { "title": "Espalier", "body": "Something changed on your Mac." },
               "sound": "default", "mutable-content": 1 },
      "sealed": "<base64>" }

`collapse` is the `apns-collapse-id`. A Live Activity's content is
`{ "sealed": "<base64>" }`; one is started with `"attributes-type":
"WorkActivityAttributes"` and `"attributes": {}`, pushed to the topic
`<bundle ID>.push-type.liveactivity`. iOS shows one as out of date 30 minutes
after its last push, and takes it off the Lock Screen 15 minutes after `end`.

A push's `sealed` is at most 4096 characters, and Apple takes 4096 bytes in
all; `collapse` is at most 64 bytes. A push over that, or over the hourly
limit, is dropped, as is a push token whose `topic` isn't one the relay pushes
to. While pushes wait for Apple, a newer `update` replaces the last.

A token Apple says is gone is forgotten, and so is the `activity` token once
`end` is sent.
