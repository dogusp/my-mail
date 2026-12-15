#!/usr/bin/env python3
"""SubagentStop hook: a subagent may not stop without a written report.

Subagents sometimes end their run without a final message, and the main session is left with
nothing to act on. When the subagent's last message is missing or too short to be a report, this
hook blocks the stop once and tells it to write one. On the second stop (`stop_hook_active`) it
always lets the subagent go, so it can never loop.

Reads the hook's JSON on stdin; prints the hook's JSON answer on stdout.
"""

import json
import sys

MIN_REPORT_CHARS = 80

REASON = (
    "You stopped without a final report. Write it now as your last message: what you changed "
    "(files), every command you ran with its real result (tests run/passed/failed, failures with "
    "their output), and anything left undone or not verified. Then stop."
)


def last_text_from_transcript(path):
    """Return the text of the last assistant message in a JSONL transcript, or ''."""
    last = ""
    try:
        with open(path, encoding="utf-8") as transcript:
            for line in transcript:
                try:
                    entry = json.loads(line)
                except ValueError:
                    continue
                if entry.get("type") != "assistant":
                    continue
                content = (entry.get("message") or {}).get("content")
                if isinstance(content, str):
                    text = content
                elif isinstance(content, list):
                    text = "\n".join(
                        part.get("text", "")
                        for part in content
                        if isinstance(part, dict) and part.get("type") == "text"
                    )
                else:
                    text = ""
                if text.strip():
                    last = text
    except OSError:
        return ""
    return last


def main():
    try:
        event = json.load(sys.stdin)
    except ValueError:
        return 0
    if event.get("stop_hook_active"):
        return 0

    text = event.get("last_assistant_message")
    if not isinstance(text, str):
        path = event.get("agent_transcript_path") or event.get("transcript_path") or ""
        text = last_text_from_transcript(path) if path else ""

    if len(text.strip()) < MIN_REPORT_CHARS:
        json.dump({"decision": "block", "reason": REASON}, sys.stdout)
    return 0


if __name__ == "__main__":
    sys.exit(main())
