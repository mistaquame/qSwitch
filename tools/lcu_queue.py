#!/usr/bin/env python3
"""Start or inspect a League queue using the local League Client API.

Usage:
  python tools/lcu_queue.py status
  python tools/lcu_queue.py solo|flex|aram|arena
  python tools/lcu_queue.py cancel
  python tools/lcu_queue.py leave

This only creates the lobby and starts matchmaking. Accept the ready check
yourself in the League client; the script never auto-accepts.
"""

import argparse
import base64
import json
import ssl
import subprocess
import sys
import urllib.error
import urllib.request
from pathlib import Path

QUEUES = {"solo": 420, "flex": 440, "aram": 450, "arena": 1700}


def find_lockfile() -> Path:
    command = (
        "(Get-Process LeagueClientUx,LeagueClient -ErrorAction SilentlyContinue "
        "| Where-Object { $_.Path } | Select-Object -First 1).Path"
    )
    try:
        process_path = subprocess.check_output(
            ["powershell", "-NoProfile", "-Command", command],
            text=True,
            stderr=subprocess.DEVNULL,
            timeout=10,
        ).strip()
        if process_path:
            lockfile = Path(process_path).with_name("lockfile")
            if lockfile.is_file():
                return lockfile
    except (OSError, subprocess.CalledProcessError, subprocess.TimeoutExpired):
        pass
    fallback = Path(r"C:\Riot Games\League of Legends\lockfile")
    if fallback.is_file():
        return fallback
    sys.exit("League client lockfile not found. Is League open?")


class Lcu:
    def __init__(self, lockfile: Path):
        fields = lockfile.read_text(encoding="utf-8").strip().split(":")
        if len(fields) != 5 or fields[4] != "https":
            sys.exit("Unexpected League lockfile format.")
        _, _pid, port, password, _ = fields
        token = base64.b64encode(f"riot:{password}".encode()).decode()
        self.base = f"https://127.0.0.1:{port}"
        self.headers = {
            "Authorization": f"Basic {token}",
            "Content-Type": "application/json",
        }
        self.opener = urllib.request.build_opener(
            urllib.request.ProxyHandler({}),
            urllib.request.HTTPSHandler(context=ssl._create_unverified_context()),
        )

    def request(self, method: str, path: str, body=None, required: bool = True):
        data = json.dumps(body).encode() if body is not None else None
        request = urllib.request.Request(
            self.base + path, data=data, headers=self.headers, method=method
        )
        try:
            with self.opener.open(request, timeout=5) as response:
                raw = response.read().decode("utf-8", "replace")
                return json.loads(raw) if raw.strip() else None
        except urllib.error.HTTPError as error:
            detail = error.read().decode("utf-8", "replace")[:400]
            if not required:
                return None
            sys.exit(f"{method} {path} failed: HTTP {error.code} {detail}")
        except urllib.error.URLError as error:
            sys.exit(f"Could not reach League client API: {error.reason}")


def show_status(client: Lcu) -> None:
    phase = client.request("GET", "/lol-gameflow/v1/gameflow-phase")
    print(f"Phase: {phase}")
    lobby_ready = client.request(
        "GET", "/lol-lobby/v2/eligibility/initial-configuration-complete", required=False
    )
    platform_ready = client.request(
        "GET", "/lol-platform-config/v1/initial-configuration-complete", required=False
    )
    print(f"Lobby config ready: {lobby_ready} (platform: {platform_ready})")
    lobby = client.request("GET", "/lol-lobby/v2/lobby", required=False)
    if isinstance(lobby, dict):
        queue_id = (lobby.get("gameConfig") or {}).get("queueId")
        print(f"Lobby queueId: {queue_id}")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "action",
        nargs="?",
        default="status",
        choices=["status", *QUEUES, "cancel", "leave"],
    )
    parser.add_argument("--lockfile", type=Path, help="Override League lockfile path")
    args = parser.parse_args()

    client = Lcu(args.lockfile or find_lockfile())
    if args.action == "status":
        show_status(client)
        return

    phase = client.request("GET", "/lol-gameflow/v1/gameflow-phase")
    if args.action == "cancel":
        client.request("DELETE", "/lol-lobby/v2/lobby/matchmaking/search")
        print("Matchmaking search cancelled.")
        return
    if args.action == "leave":
        client.request("DELETE", "/lol-lobby/v2/lobby")
        print("Left the lobby.")
        return

    queue_id = QUEUES[args.action]
    if phase not in ("None", "Lobby"):
        sys.exit(f"League phase is {phase!r}; expected None or Lobby. Not starting {args.action}.")
    client.request("POST", "/lol-lobby/v2/lobby", {"queueId": queue_id})
    client.request("POST", "/lol-lobby/v2/lobby/matchmaking/search")
    print(f"Started {args.action} ({queue_id}) matchmaking. Accept the ready check in League yourself.")


if __name__ == "__main__":
    main()
