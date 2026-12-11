#!/usr/bin/env python3
"""Upload Dexa's reference voice sample to ElevenLabs and store ELEVENLABS_VOICE_ID in secrets.toml."""

from __future__ import annotations

import argparse
import http.client
import json
import os
import re
import sys
import uuid
from pathlib import Path

DEFAULT_WAV = Path("/home/daniel/Projects/dexa/assets/voices/dexa.wav")


def default_secrets_path() -> Path:
    """Resolve secrets.toml alongside HOMEPOD_CONFIG, /etc/homepod, or ~/.config/homepod."""
    cfg_override = os.environ.get("HOMEPOD_CONFIG")
    if cfg_override:
        return Path(cfg_override).expanduser().parent / "secrets.toml"
    etc_cfg = Path("/etc/homepod/config.toml")
    etc_sec = Path("/etc/homepod/secrets.toml")
    if etc_cfg.exists() or etc_sec.exists():
        return etc_sec
    xdg = Path(os.environ.get("XDG_CONFIG_HOME") or (Path.home() / ".config"))
    return xdg / "homepod" / "secrets.toml"


def read_toml_key(path: Path, key: str) -> str | None:
    """Read a top-level string value from a TOML file without external dependencies."""
    if not path.is_file():
        return None
    text = path.read_text(encoding="utf-8")
    try:
        import tomllib  # Python 3.11+
        val = tomllib.loads(text).get(key)
        return str(val) if isinstance(val, str) and val else None
    except ImportError:
        pass
    pattern = re.compile(rf'^\s*{re.escape(key)}\s*=\s*["\']([^"\']*)["\']', re.MULTILINE)
    m = pattern.search(text)
    return m.group(1) if m and m.group(1) else None


def upsert_secret(path: Path, key: str, value: str) -> None:
    """Write or update `key = "value"` in `path` and ensure 0o600 permissions."""
    path.parent.mkdir(parents=True, exist_ok=True)
    escaped = value.replace("\\", "\\\\").replace('"', '\\"')
    new_line = f'{key} = "{escaped}"'
    if path.is_file():
        content = path.read_text(encoding="utf-8")
        pattern = re.compile(rf"^\s*{re.escape(key)}\s*=.*$", re.MULTILINE)
        if pattern.search(content):
            updated = pattern.sub(new_line, content, count=1)
        else:
            sep = "" if (not content or content.endswith("\n")) else "\n"
            updated = f"{content}{sep}{new_line}\n"
    else:
        updated = f"{new_line}\n"

    tmp = path.with_name(f"{path.name}.tmp.{os.getpid()}")
    fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as f:
            f.write(updated)
    except Exception:
        tmp.unlink(missing_ok=True)
        raise
    os.chmod(tmp, 0o600)
    os.replace(tmp, path)
    os.chmod(path, 0o600)


def build_multipart(name: str, wav_path: Path) -> tuple[str, bytes]:
    """Construct multipart/form-data payload for ElevenLabs POST /v1/voices/add."""
    boundary = f"----HomepodBoundary{uuid.uuid4().hex}"
    wav_bytes = wav_path.read_bytes()
    parts = [
        (
            f"--{boundary}\r\n"
            f'Content-Disposition: form-data; name="name"\r\n\r\n'
            f"{name}\r\n"
        ).encode("utf-8"),
        (
            f"--{boundary}\r\n"
            f'Content-Disposition: form-data; name="description"\r\n\r\n'
            f"Dexa HomePod calm smart speaker voice\r\n"
        ).encode("utf-8"),
        (
            f"--{boundary}\r\n"
            f'Content-Disposition: form-data; name="files"; filename="{wav_path.name}"\r\n'
            f"Content-Type: audio/wav\r\n\r\n"
        ).encode("utf-8"),
        wav_bytes,
        f"\r\n--{boundary}--\r\n".encode("utf-8"),
    ]
    return f"multipart/form-data; boundary={boundary}", b"".join(parts)


def upload_voice(api_key: str, wav_path: Path, name: str) -> str:
    """POST voice sample to ElevenLabs /v1/voices/add and return the created voice_id."""
    content_type, body = build_multipart(name, wav_path)
    conn = http.client.HTTPSConnection("api.elevenlabs.io", timeout=60)
    try:
        headers = {
            "xi-api-key": api_key,
            "Content-Type": content_type,
            "Content-Length": str(len(body)),
            "Accept": "application/json",
        }
        conn.request("POST", "/v1/voices/add", body=body, headers=headers)
        resp = conn.getresponse()
        raw = resp.read().decode("utf-8", errors="replace")
        if resp.status < 200 or resp.status >= 300:
            raise RuntimeError(f"ElevenLabs API error {resp.status}: {raw}")
        data = json.loads(raw)
        voice_id = data.get("voice_id")
        if not voice_id:
            raise RuntimeError(f"ElevenLabs response missing voice_id: {raw}")
        return str(voice_id)
    finally:
        conn.close()


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Clone Dexa voice in ElevenLabs and save voice_id to secrets.toml")
    parser.add_argument("--wav", type=Path, default=DEFAULT_WAV, help=f"Reference WAV path (default: {DEFAULT_WAV})")
    parser.add_argument("--name", type=str, default="Dexa", help='Voice name in ElevenLabs (default: "Dexa")')
    parser.add_argument("--secrets", type=Path, default=None, help="Path to secrets.toml")
    args = parser.parse_args(argv)

    wav_path = args.wav.expanduser()
    if not wav_path.is_file():
        print(f"error: WAV file not found: {wav_path}", file=sys.stderr)
        return 1

    secrets_path = args.secrets.expanduser() if args.secrets else default_secrets_path()
    api_key = os.environ.get("ELEVENLABS_API_KEY", "").strip() or (read_toml_key(secrets_path, "ELEVENLABS_API_KEY") or "")
    if not api_key:
        print(f"error: ELEVENLABS_API_KEY not found in env or {secrets_path}", file=sys.stderr)
        return 1

    voice_id = upload_voice(api_key, wav_path, args.name)
    upsert_secret(secrets_path, "ELEVENLABS_VOICE_ID", voice_id)
    print(f"ELEVENLABS_VOICE_ID={voice_id}")
    print(f"Saved to {secrets_path} (mode 0600)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
