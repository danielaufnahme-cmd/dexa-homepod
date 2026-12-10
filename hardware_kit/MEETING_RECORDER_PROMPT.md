# Dexa Homepot — Gesture-Triggered Meeting Recorder & Summarizer Prompt for Claude Code

Copy and paste the prompt below into **Claude Code** inside `/home/daniel/Projects/dexa_homepot/software`:

---

```markdown
Work inside `/home/daniel/Projects/dexa_homepot/software` (Rust + Slint workspace `homepot` + Python `vision/vision.py`). Build directly on the existing codebase (`bus.rs`, `services/`, `tools/productivity.rs`, `voice/`, `ui/`, `web_panel.rs`) without rewriting from scratch, and keep desktop dev fallbacks graceful when Pi hardware (camera/APA102/I2C) is absent.

### Goal
Implement a smooth **Gesture-Triggered Meeting & Conversation Recorder + Summarizer** so holding a deliberate hand gesture starts silent background recording (`● REC`), holding the same gesture again (or tapping the pill) stops recording, and within ~2–4 seconds an on-screen pop-up opens a structured **Claude Sonnet 5.5** summary saved permanently in a searchable **Summarized** section on both the 5.0" touchscreen and `http://homepot:8080` (Tailscale phone access).

---

### 1. Deliberate Gesture Start / Stop (`vision/vision.py` & `services/vision.rs`)
- In `vision/vision.py`, add a `meeting_toggle` gesture detector (default: **OK sign 👌** or **3-finger hold** held steady for **1.2 seconds** continuous) with a 3-second cooldown after triggering so normal hand movement while talking never accidentally starts or stops recording.
- In `homepot/src/services/vision.rs`, add `"meeting_toggle" -> "toggle_meeting_recording"` to the default `gesture_map` (also rebindable in the Custom Gesture Mapper on `http://homepot:8080`).
- Add `Command::ToggleMeetingRecording`, `Command::OpenMeetingSummary(String)`, and `Event::MeetingState { recording: bool, summarizing: bool, elapsed_s: u64 }`, `Event::MeetingSummaryReady { id: String, title: String, duration_s: u64 }`, `Event::MeetingsUpdated` in `homepot/src/bus.rs`.
- While recording is active:
  - **Pause wake-word triggering** in `voice/mod.rs` so saying "Dexa" in conversation does not interrupt the recording.
  - **Inhibit battery auto-shutdown** (screen may still dim/sleep after 30 s to save battery while recording continues).
  - **Silent visual feedback (no spoken announcement):** Illuminate 1 of the ReSpeaker HAT's APA102 RGB LEDs in steady soft red (when LED service is present) and show the compact `● REC 00:00` pill on screen.

---

### 2. Chunked Recording, Live Background Transcription & Claude Sonnet 5.5 Summary (`homepot/src/services/meetings.rs`)
- Create `homepot/src/services/meetings.rs` and wire it into `ServiceState`:
  - Subscribe to `MicHandle` (`16 kHz` mono PCM) and stream audio safely to disk in **45-second WAV chunks** under `<data_dir>/meetings/<id>/chunks/` (crash-safe and Wi-Fi drop safe).
  - **Background Deepgram `nova-3` chunk transcription:** As each 45 s chunk closes, send it immediately in the background to Deepgram (`model=nova-3&language=multi&diarize=true&smart_format=true&punctuate=true`) so speaker labels (`Speaker 1`, `Speaker 2`, etc.) are preserved and most of the transcript is already ready before you stop talking.
  - If Face ID recognized a registered user recently around start/during the meeting, attach known participant hints cleanly in metadata.
  - **Offline retry queue:** If Wi-Fi drops mid-meeting, keep completed chunks queued in `pending.json` and transcribe automatically when connectivity returns.
  - **On Stop:** Flush the final partial chunk, emit `Event::MeetingState { recording: false, summarizing: true, .. }`, wait for the final chunk transcript, assemble the full speaker-tagged `transcript.txt`, and call **Claude Sonnet 5.5 (`claude-sonnet-5-5`)** requesting strict JSON:
    ```json
    {
      "title": "Short descriptive title",
      "language": "en|de|cs",
      "key_points": ["..."],
      "decisions": ["..."],
      "action_items": ["..."]
    }
    ```
  - Persist `summary.json`, `summary.md`, and `transcript.txt` inside `<data_dir>/meetings/<id>/`.
  - Respect a configurable `delete_audio_after_summary: bool` privacy toggle (default `false` or configurable in Web Panel) to remove `chunks/*.wav` after a successful summary.
  - Emit `Event::MeetingState { recording: false, summarizing: false, elapsed_s: 0 }`, `Event::MeetingsUpdated`, and `Event::MeetingSummaryReady { id, title, duration_s }`.

---

### 3. Voice Search Tool Over Past Meetings (`homepot/src/tools/productivity.rs`)
- Add a read-only `meetings_search` tool (and `meetings_latest`) registered in `tools/mod.rs` so the user can ask Dexa by voice later (e.g., *"What did my father say about the deadline last week?"*) and Claude Sonnet 5.5 searches saved `summary.json` and `transcript.txt` files to answer accurately.

---

### 4. Touchscreen UI (`ui/main.slint`, `ui/overlays.slint`, `src/ui/mod.rs`)
- **Top-Corner Recording Pill (`● REC 04:12`):** Compact dark pill with pulsing red dot + live elapsed timer whenever recording is active (1-tap on the pill stops recording cleanly). Show a subtle `"Summarizing..."` pill state while Claude builds the summary.
- **Summary Ready Pop-Up Banner:** Slides in smoothly when `Event::MeetingSummaryReady` fires (`"Summary Ready: <Title> — Tap to View"`), auto-dismissing after 15 s if ignored. Tapping opens the structured summary overlay immediately.
- **Structured Summary Overlay (clean on both 800×480 and 480×320):**
  - Header with **Title**, **Date**, **Duration**, and Close button.
  - Tab toggle between **Summary** and **Transcript**.
  - Scrollable **Key Points**, **Decisions**, and **Action Items** sections — each action item has a 1-tap **`+ Reminder`** button that adds it straight into `timers`/`lists`.
- **On-Device "Summarized" History Drawer/Tab:** Accessible from Settings / Home so you can browse and reopen any saved meeting summary directly on the 5.0" touchscreen.

---

### 5. Web Control Panel "Summarized" Section (`homepot/src/services/web_panel.rs`)
- Add endpoints:
  - `GET /api/meetings` — list saved meeting summaries (newest first, optional `?q=` search filter).
  - `GET /api/meetings/detail?id=<id>` — return full `summary.json` + `transcript.txt` + `summary.md`.
  - `POST /api/meetings/toggle` — start/stop recording remotely from phone.
  - `POST /api/meetings/rename-speaker` — rename e.g. `Speaker 1` → `Dad` across the meeting's transcript & summary.
  - `POST /api/meetings/settings` — toggle `delete_audio_after_summary`.
  - `DELETE /api/meetings?id=<id>` — delete a saved meeting cleanly (reject path traversal).
- Add a clean **Summarized** tab in `http://homepot:8080` (accessible on your phone over Tailscale) with live recording status + Start/Stop button, full-text search bar, structured summary cards, speaker renaming, Copy Markdown button, Delete button, and the raw-audio privacy toggle.

---

### Verification
1. Write unit tests in `homepot/src/services/meetings.rs` covering 45 s WAV chunk rotation, offline pending-chunk queue persistence, Claude JSON summary parsing (including fenced JSON extraction), speaker renaming, and `meetings_search` tool queries.
2. Run `cargo check` and `cargo test` inside `/home/daniel/Projects/dexa_homepot/software` and confirm all tests pass.
3. Run `python3 -m py_compile vision/vision.py` and verify zero syntax errors.
4. Launch `homepot` and verify `http://localhost:8080` renders the **Summarized** tab cleanly and `GET /api/meetings` returns `200 OK`.
```
