# Contract: live computer screen as H.264, 2026-12-27

Status: **draft.** Built from the code at a233fbca29 plus the local Mac sender. Nothing here has run end to end. Amend it in the same change that learns otherwise.
MUST, MUST NOT and MAY are normative. Every client lane (iOS, Android, web, phone layout, PWA, Desktop) builds against this file.

Scope: a paired Mac's screen. Cloud, Linux, Windows and older Macs keep RFB at `/ws/computers/:id/vnc`, unchanged.

## 1. Path of a frame

`sc_capture --codec h264` → phone-remote `/stream` (loopback) → allternit-api `/ws/computers/:id/stream` → relay or mesh → client.

- Clients talk to allternit-api only. phone-remote is never exposed or forwarded: it trusts loopback without a token on `/hello`, `/frame`, `/start`, `/input`.
- Relay: no change. The client asks for a socket ticket for the path; `/ws` is already in `is_allowed_runtime_path` (`runtime_relay.rs`). The relay carries binary as base64, about a third more data on the runtime's uplink.

## 2. Finding out it is available

`GET` view status gains one additive field. RFB fields do not change.

```json
"ws": { "vnc": "/ws/computers/ID/vnc", "stream": "/ws/computers/ID/stream",
        "direct": { "host": "100.x.y.z", "port": 8478 } }
```

- `ws.stream` is present only when this Mac can send H.264 now (macOS, sender present, Screen Recording allowed). Absent means use RFB. Old clients ignore it; new clients MUST accept its absence.
- `ws.streamOff`, only when `ws.stream` is absent and someone can change that at the Mac: `turned_off` or `permission_needed`.
- `ws.direct` is optional: see section 9.
- The client MUST check that `ws.stream` equals the path it expects for that id, as it does for `vnc`.

## 3. Opening the socket

`GET /ws/computers/:id/stream?token=T`

- `T` is the existing computer token with purpose `vnc` and its `read_only` claim. Purpose `embed` MUST be refused.
- The same checks as `/vnc` apply, from the same functions: signature, expiry, computer id, user, running state, lease match, `read_only_unless_controller`. A failed lookup means read-only.
- The lease is checked again while the socket is open (`LeaseGuard`), as for `/vnc`.

## 4. Server to client

Text messages are JSON; binary messages are video. A client MUST ignore a JSON `type` it does not know.

| Message | When |
|---|---|
| `{"type":"hello","v":1,"codec":"h264","width":W,"height":H,"fps":F,"readOnly":B}` | First, before any video. `width`/`height` are encoded pixels |
| `{"type":"screen","width":W,"height":H}` | Size changed. The next binary message is a keyframe |
| `{"type":"ack","seq":N}` | Highest input sequence number handled |
| `{"type":"bye","reason":R}` | Before a deliberate close; reasons in section 7 |

**Binary:** a 12-byte header, then exactly one H.264 access unit in Annex-B form.

| Bytes | Meaning |
|---|---|
| 0 | Version, `1` |
| 1 | Flags. Bit 0: keyframe |
| 2-3 | Zero |
| 4-7 | Frame number, big-endian, +1 per access unit the sender encoded |
| 8-11 | Time in ms the sender received the encoded frame, big-endian, wraps. Only differences mean anything |

- Main profile, no B-frames, keyframe at least every 2 s, each keyframe preceded by its SPS and PPS.
- A still screen repeats its picture about once a second. Ten seconds with no binary message means the stream has stalled; less would mistake one large picture on a slow connection for a dead one.

## 5. Falling behind

- The client sends `{"type":"got","frame":N}` for the newest frame it has received, one per binary message or the latest every 50 ms. The sender counts a frame as outstanding until then. This is required: Desktop's relay tunnel and the cloud relay both queue without a limit, so the sender's own socket never looks full.
- The sender keeps at most 512 KB outstanding or unsent per viewer. Over that it drops **everything up to the next keyframe** and asks the encoder for one. It MUST NOT drop a single delta frame and carry on.
- A client that sees a gap in frame numbers, or a decoder error, stops showing deltas, and resumes at the first keyframe it gets, which may be the very frame that shows the gap. If that frame is not a keyframe it sends `{"type":"keyframe"}`. At most one request per 500 ms; the server also limits them.
- Relay rate: the encoder ceiling is 20 Mbit/s, which base64 makes about 27. `{"type":"quality","maxKbps":N}` lets a client lower it; clients on the relay start at 6000. The sender applies it while running.

## 6. Client to server

All JSON text. Coordinates are encoded pixels, as given by the last `hello` or `screen`.

| Message | Notes |
|---|---|
| `{"type":"move","seq":N,"x":X,"y":Y}` | Newest wins. MAY be coalesced; never across a button change |
| `{"type":"button","seq":N,"button":"left\|right","down":B,"x":X,"y":Y}` | |
| `{"type":"scroll","seq":N,"dx":X,"dy":Y,"x":X,"y":Y}` | `dx`/`dy` are wheel lines, not pixels; fractions add up. Clients convert. Positive is down and right |
| `{"type":"key","seq":N,"keysym":K,"down":B}` | X11 keysyms. Super (0xffeb, 0xffec) is Command and Alt (0xffe9, 0xffea) is Option. noVNC on Apple devices sends Command as Alt, so a client that borrows its keyboard converts |
| `{"type":"got","frame":N}`, `{"type":"keyframe"}`, `{"type":"quality",...}` | Allowed for watchers. No `seq` |

- `seq` starts at 1 per socket and rises by 1. The server drops any `seq` it has already handled.
- A read-only socket MUST have its input dropped in allternit-api, before phone-remote sees it.
- When a socket closes or loses control, the server releases every button and key that socket holds down.

## 7. Endings and fallback

| `bye` reason | Client does |
|---|---|
| `control_changed` | Reconnect to watch |
| `permission_needed` | Say that Screen Recording is off on that Mac; do not retry on its own |
| `sender_unavailable` | Fall back to RFB **once** for this viewing session |
| `computer_gone` | Stop |
| `turned_off` | Say that it was turned off on that Mac. Do not retry or fall back by itself |

Any other close: retry with a new token at 0.5, 1, 2, then 4 s, then stop and offer Retry. If no first picture arrives within 5 s of the socket opening, fall back to RFB once. Never alternate between the two.

## 8. allternit-api to phone-remote

- `GET ws://127.0.0.1:8477/stream` with header `Authorization: Bearer KEY`. Loopback MUST still present the key.
- Desktop makes `KEY` once per launch and gives it to both processes it starts. It is not the pairing token: that one changes each time a viewer disconnects.
- **Availability:** plain `GET http://127.0.0.1:8477/stream` with the same key answers 200 `{"available":true}` or `{"available":false,"reason":"permission_needed"|"sender_unavailable"}`; 403 without the key. It MUST NOT start a capture, and it answers from a value cached for up to 10 s. allternit-api asks with a 300 ms limit; no answer means unavailable.
- allternit-api MUST NOT pass the key on to processes it starts.
- `/stream` uses its own H.264 `Capture`. `/frame` and `/ws` stay JPEG and stay single-viewer. `/stream` allows several viewers from one encoder; only the socket allternit-api marks as controlling may send input.
- The capture starts with the first viewer and stops within 10 s of the last one leaving.

- **Switch:** Desktop starts phone-remote with `ALLTERNIT_SCREEN_SHARING=on|off`, off until the person turns it on. Off refuses everything except `/healthz` and the availability answer.

## 9. Direct connection

Same path, token and messages, dialed over the person's own private network (mesh) instead of the relay.

**On the Mac**

- Desktop picks a free loopback port and starts allternit-api with `ALLTERNIT_SCREEN_DIRECT_ADDR=127.0.0.1:PORT`. allternit-api ignores any address that is not loopback. No variable, or a failed bind: no direct, everything else runs as before.
- That listener serves `GET /ws/computers/:id/stream` and nothing else; any other path is 404. At most 8 connections at once; a connection that has not become a WebSocket within 10 s is closed. It does not start without `ALLTERNIT_DESKTOP_WS_SECRET` (Desktop always sets one): the local-development fallback secret can be guessed. The token is the whole credential: a mesh connection arrives as loopback, so loopback MUST NOT be trusted for anything here.
- Desktop runs a separate `mesh-node --forward PORT --listen 8478`, hostname `allternit-desktop-screen`, own data folder, key in `MESH_AUTH_KEY` (never argv). It runs only while the screen sharing switch is on, allternit-api is ready and Desktop is signed in, with one data folder per account. Turning the switch off stops it. Neither allternit-api's main port nor 8477 is ever forwarded.
- Desktop's mesh bridge (`ALLTERNIT_MESH_BRIDGE_URL`) gains `GET /mesh/screen`, same secret header as `/mesh/tcp`: 200 `{"host":"100.x.y.z","port":8478}` while the node is up, 404 otherwise, 403 without the secret.

**Discovery.** View status gains `ws.direct`: `{"host":"100.x.y.z","port":8478}`. It is present only when `ws.stream` is present, the listener is bound and the bridge answered 200 within 300 ms. A client MUST ignore it unless `host` is an IPv4 address in 100.64.0.0/10 and `port` is 1-65535, and MUST build the URL from its own expected path, never from the server's text.

**Choosing a path**

1. Direct is dialed only when `ws.direct` is present and the client's mesh is already up. In Desktop that means the mesh node for that address is running (it has one per address), so the first viewing after a launch uses the relay. Otherwise the relay is dialed at once, and the client MAY bring its mesh up in the background for next time.
2. When direct is dialed, the relay is dialed 1.5 s later, or at once if direct fails first. If the relay fails, direct still gets the rest of its own time to say `hello` (iOS: 5 s from dialing; Desktop: 15 s to open, then 5 s).
3. The winner is the first socket to receive `hello`. The loser is closed, and anything it delivers later is ignored.
4. Until there is a winner the client sends nothing on either socket. The winner's messages from `hello` on are handled in order; none is lost.
5. Both sockets may use the same token. Closing the loser MUST NOT release control.
6. The 6000 kbps start (section 5) is for a relay winner only. A direct winner sends no `quality` at the start.
7. `bye` from one socket before there is a winner ends the race only for `turned_off`, `permission_needed`, `control_changed` and `computer_gone`. With `sender_unavailable` the other socket continues.
8. **Moving to direct.** A viewing that started on the relay because the client's mesh was not up moves to direct once the mesh is up, at most once per viewing. The client gets a new view status and a new token (tokens last 300 s), opens a second stream over direct only, and swaps when that one has decoded its first picture. Until then the relay stream keeps the picture and all input. It swaps only while no key or button is held, sends input on one stream only, and closes the relay stream after the swap. If direct fails, nothing visible happens and it is not tried again. The line changes with the swap. A stream never moves from direct to the relay by itself; a break follows section 7.

**Which clients.** Direct: iOS and Desktop. Relay only: browsers (web, phone layout, PWA), which cannot join the mesh, and the Google Play version of Android, which ships no mesh library (Eoj, 2026-12-27).

**Saying how it is connected.** While live H.264 is shown, the client shows one line taken from the winning socket: "Over your private network" or "Through Allternit" (Eoj, 2026-12-27). Never "directly": mesh traffic may pass through our own mesh relay server. RFB, and a Mac showing its own screen, show no line.

- iOS has **one** `StartProxy` target per mesh node (`infrastructure/mesh/tsnet-ios/mesh.go`), used for the paired instance. The screen uses the added `StartProxyFor(host, port)` and `StopProxyFor(host, port)`, which leave that one alone.

## 10a. The same Mac under two ids

A runtime lists the account's other paired machines as mirror rows (`provider` `fabric`, `native_id` = the paired machine). When that machine runs Allternit Desktop it also has its own computer row, on its own runtime. Decided 2026-12-27: picking the Mac anywhere gives live video when that Mac offers it.

- **Screen:** the client asks the Mac's own runtime for its host computer and view status. With `ws.stream`, that computer is viewed. Without it, or when that runtime does not answer, the mirror row is viewed over RFB as before, with no error.
- **Control:** input is governed by the lease on the Mac's own runtime. Taking control also takes the mirror's lease on the runtime that lists it, so bots driven from there stop too. Both are renewed and released together, each with its own `acquired_at`. If the second one cannot be taken, the first is released and the person is told. The holder shown is the Mac's own, or the mirror's when the Mac itself has none.
- **Cards:** safety, approval, needs-you, secret and working cards show for both ids. An answer goes to the runtime that raised the card, never to another one. Across runtimes the person is proved with their own signed-in session token in `X-Allternit-Human-Proof`; Desktop's window proof is valid only on its own Mac and MUST NOT be sent to another. Without a session token the card says to sign in and nothing is sent.

## 10. Open

1. Closed: a listener that serves only `/stream` (section 9).
2. Closed: Desktop joins with its own screen node while the switch is on (section 9). One more private-network device per sharing Mac, agreed by Eoj 2026-12-27.
3. Locked Mac, and macOS asking again about screen capture: not tried.
4. phone-remote has no Windows H.264 source, so Windows stays on RFB.
5. `sc_capture` does not follow a display resolution change while running; only a restart sends a new `screen`.
6. Relay data: at 6 Mbit/s an hour is about 2.7 GB. Today only the bytes per socket are stored (`close_relay_socket`). `record_relay_egress`, which holds the daily cap (`max_relay_mb_per_day`, default 100) and feeds the $0.02 per MB usage estimate, has no caller. Turning that on unchanged would stop video after about two minutes a day, or value an hour at about $54. Eoj decides the limits before anyone wires it.
7. `/stream` has no Mac sign-in behind it, where RFB asks for one. The account, the token, the control lease and macOS Screen Recording are what protect it. Decided 2026-12-27: the Mac also has its own switch, off at first, that covers `/stream` and the older `/frame`, `/input`, `/start` and `/ws`. While it is off, availability answers `{"available":false,"reason":"turned_off"}`, `ws.stream` is absent and `ws.streamOff` is `turned_off` (or `permission_needed`), and clients use RFB, which macOS guards with its own switch and sign-in. Turning it off ends an open stream with `bye` `turned_off`.
8. The lowest `quality` any viewer asks for applies to all of them, a watcher's included.
9. A keyframe can pass 1 MB (some WebSocket clients stop there by default). Clients MUST accept messages up to 16 MB, the limit allternit-api uses.
10. The Mac's pointer is in the picture and its position is not reported. If someone moves the Mac's own mouse, a client that taps "where the pointer is" can miss. So a client sends the position it means with every `button`, and moves the pointer there first.
11. There is no clipboard message, so "send clipboard" works only over RFB.
12. The Mac never reorders frames (`AllowFrameReordering` is off). A decoder that holds pictures back should be told so (low latency mode).
