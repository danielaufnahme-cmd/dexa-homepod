# dexa_link

Wire protocol between the Dexa HomePod (Raspberry Pi, crate `homepod`) and the PC companion
(`pc_companion`). Types only: serde, no I/O. Protocol version: `PROTOCOL_VERSION = 1`.

The HomePod side adds `dexa_link = { path = "../dexa_link" }` and serves the endpoints below.

## Transport

* Plain HTTP on port **8080** of the HomePod. The companion tries `http://10.55.0.1:8080` (USB-C
  gadget link) first, then the configured LAN/Tailscale URL (default `http://homepod:8080`), and
  re-probes every few seconds, so it returns to USB when the cable is plugged in.
* **The PC never listens.** PC to HomePod = HTTP requests. HomePod to PC = one long-lived response
  the PC opens.
* **Auth:** every request carries `X-Dexa-Token: <shared pairing token>` (`dexa_link::TOKEN_HEADER`).
  Compare in constant time; answer `401` when missing or wrong. The token lives only in config files.

## Endpoints (HomePod serves)

| Method and path | Meaning |
|---|---|
| `GET /api/status` | Reachability probe and status. Body `HomepodStatus` JSON: `protocol`, optional `name`, `version`, `battery_percent`, `charging`, `now_playing {title, artist?, playing}`. 200 on success. |
| `POST /api/link/event` | PC to HomePod message. Body: one `Frame<ToHomepod>` JSON. Answer `204` (or `200`); `400` for a malformed or wrong-version frame; `401` for a bad token. |
| `GET /api/link/stream` | HomePod to PC. Keep the response open and write one `Frame<ToPc>` JSON object per line (`\n`-terminated, no pretty printing). Send `{"v":1,"msg":{"type":"ping"}}` about every 15 s: the companion closes and reconnects after 45 s of silence. Only one stream per token is needed; a new one replaces the old. |

Every message is a frame `{"v":1,"msg":{"type":"<name>", ...}}`. Unknown fields are ignored; a
different `v` is rejected (`decode_line` returns `LinkError::Version`). Use `encode_line` /
`decode_line`: they enforce `MAX_FRAME_BYTES` (8 MiB).

## Messages HomePod to PC (`ToPc`, on the stream)

| `type` | Fields | Effect on the PC |
|---|---|---|
| `ping` | | keep-alive |
| `chat` | `text` | shown in the chat view |
| `macro` | `id` | runs the macro with this id **from the PC's own config**; unknown id is refused. Never a command line. |
| `restart` | | reboots the PC only if `[restart] enabled = true` in the PC config |
| `brightness` | `output`, `percent` | `ddcutil setvcp 10` on the configured display of that output |
| `night_light` | `on`, `temperature` (K, default 4500) | starts/stops `gammastep` |
| `screenshot` | `request_id` | active-window PNG, answered with `screenshot_reply` (switchable off in the PC config; a desktop notification is shown every time) |
| `voice_note` | `markdown`, `created` (ISO-8601) | appended to `<inbox>/voice-YYYY-MM-DD.md` |
| `git_sync` | `request_id` | fetch + status of the configured repos, answered with `git_sync_result` |
| `wheel` | `delta` | knob detents (shown only) |
| `volume` | `percent` | HomePod volume (shown only) |

## Messages PC to HomePod (`ToHomepod`, `POST /api/link/event`)

| `type` | Fields | When |
|---|---|---|
| `hello` | `version` | after every (re)connect |
| `telemetry` | `cpu_temp_c?`, `gpu_temp_c?`, `ram_used_mb`, `ram_total_mb`, `load [1,5,15 min]` | every ~5 s |
| `job_done` | `command`, `exit_code`, `duration_ms` | `dexa-companion notify -- <cmd>` finished |
| `chat` | `text` | typed on the PC |
| `drop` | `kind` (`link`\|`text`\|`file`), `content` | drop box (`file` = path reference only) |
| `clipboard` | `entries [{text}]` (newest first, at most 20, each at most 4 KiB, text only) | clipboard history changed; secrets are filtered on the PC |
| `macro_result` | `id`, `ok`, `message` | after `macro` |
| `restart_result` | `ok`, `message` | after `restart` |
| `control_result` | `what` (`brightness`\|`night_light`), `ok`, `message` | after those requests |
| `screenshot_reply` | `request_id`, `ok`, `png_base64?`, `error?` | PNG at most 4 MiB raw (`MAX_SCREENSHOT_PNG_BYTES`), base64 standard alphabet |
| `git_sync_result` | `request_id` (0 = automatic run on USB-C plug-in), `repos [{path, branch, ahead, behind, dirty, action, error?}]` | after `git_sync`, and when the link switches to USB |

## Message flow

```
PC                                         HomePod (:8080)
 |-- GET  /api/status ------------------->|  probe (USB url first, then LAN url)
 |<-- 200 HomepodStatus -------------------|
 |-- POST /api/link/event  hello -------->|
 |-- GET  /api/link/stream  (stays open) ->|
 |<-- {"v":1,"msg":{"type":"ping"}} -------|  every ~15 s
 |<-- {"v":1,"msg":{"type":"macro","id":"lock"}}
 |-- POST /api/link/event  macro_result -->|
 |-- POST /api/link/event  telemetry ----->|  every ~5 s
```

## Limits (constants in the crate)

`MAX_CLIPBOARD_ENTRIES` 20, `MAX_CLIPBOARD_ENTRY_BYTES` 4096, `MAX_TEXT_BYTES` 8192,
`MAX_MARKDOWN_BYTES` 65536, `MAX_SCREENSHOT_PNG_BYTES` 4 MiB, `MAX_FRAME_BYTES` 8 MiB.

## Security notes for the HomePod side

* HTTP is unencrypted: bind to the USB-C interface and the LAN/Tailscale interface only.
  Clipboard text and screenshots cross this link; prefer USB-C or Tailscale for them.
* Never turn received `id` or text into a command line. The companion does not either.
* Do not log the token.


## Added after 1.0 (protocol version stays 1)

* `ToHomepod::MicInUse { active }`: an app on the PC records the microphone (HomePod call sign, source PC).
* `ToPc::SetClipboard { text }`: put text on the PC clipboard (`wl-copy`, text on stdin).
* `ToPc::OpenUrl { url }`: open an `http`/`https` link (`xdg-open`); see `valid_open_url`.

An older build that does not know a message type logs it as a malformed frame and carries on (HomePod: `400` for that one POST), so mixed versions keep working; the new feature just does nothing until both sides are updated.
