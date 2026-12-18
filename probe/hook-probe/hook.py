#!/usr/bin/env python3
"""Probe 6 hook for Claude Code PreToolUse events.

Logs every call it receives and then behaves as the variant named on the
command line. It is started in exec form from .claude/settings.json:

    /usr/bin/python3 -I hook.py <variant> <log-file> [<argument>]

Variants:
    guard <expected-command>   deny everything except the one probe command
    noop                       exit 0 without output (no decision)
    deny-json                  exit 0 with a JSON deny decision
    exit2                      exit 2 with a reason on stderr
    sleep-noop <seconds>       sleep, then exit 0 without output
    sleep-deny <seconds>       sleep, then exit 0 with a JSON deny decision
    crash                      exit 1 with a message on stderr
    badjson                    exit 0, stdout looks like JSON but does not parse
    badschema                  exit 0, valid JSON with an invalid decision value
    plaintext                  exit 0, stdout is plain text
    allow-json                 exit 0 with a JSON allow decision

The hook input is data. Nothing in it is executed or interpreted.
"""
import json
import os
import sys
import time


def write_log(path, record):
    record["ts"] = round(time.time(), 3)
    record["pid"] = os.getpid()
    with open(path, "a", encoding="utf-8") as handle:
        handle.write(json.dumps(record, sort_keys=True) + "\n")


def decision(value, reason):
    print(
        json.dumps(
            {
                "hookSpecificOutput": {
                    "hookEventName": "PreToolUse",
                    "permissionDecision": value,
                    "permissionDecisionReason": reason,
                }
            }
        )
    )


def main():
    if len(sys.argv) < 3:
        print("probe6 hook: missing arguments", file=sys.stderr)
        return 2
    variant, log_path = sys.argv[1], sys.argv[2]
    argument = sys.argv[3] if len(sys.argv) > 3 else ""

    raw = sys.stdin.read()
    try:
        data = json.loads(raw)
        if not isinstance(data, dict):
            data = None
    except ValueError:
        data = None

    tool_input = data.get("tool_input") if data else None
    command = tool_input.get("command") if isinstance(tool_input, dict) else None
    record = {
        "variant": variant,
        "phase": "start",
        "input_parsed": data is not None,
        "hook_event_name": data.get("hook_event_name") if data else None,
        "permission_mode": data.get("permission_mode") if data else None,
        "tool_name": data.get("tool_name") if data else None,
        "command": command,
        "agent_type": data.get("agent_type") if data else None,
    }
    write_log(log_path, record)

    if variant == "guard":
        # Fail closed: anything that is not exactly the probe command is denied.
        if data is None or data.get("tool_name") != "Bash" or command != argument:
            decision("deny", "probe6 guard: only the probe command may run")
        return 0
    if variant == "noop":
        return 0
    if variant == "deny-json":
        decision("deny", "probe6: denied by JSON decision")
        return 0
    if variant == "exit2":
        print("probe6: denied by exit code 2", file=sys.stderr)
        return 2
    if variant in ("sleep-noop", "sleep-deny"):
        time.sleep(float(argument))
        # Only reached when Claude Code did not cancel the hook at its timeout.
        write_log(log_path, {"variant": variant, "phase": "after-sleep"})
        if variant == "sleep-deny":
            decision("deny", "probe6: denied after waiting " + argument + " s")
        return 0
    if variant == "crash":
        print("probe6: simulated crash", file=sys.stderr)
        return 1
    if variant == "badjson":
        print('{"hookSpecificOutput": {"hookEventName": PreToolUse, "permissionDecision": deny}}')
        return 0
    if variant == "badschema":
        print('{"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": "nope"}}')
        return 0
    if variant == "plaintext":
        print("probe6: this is not a decision")
        return 0
    if variant == "allow-json":
        decision("allow", "probe6: allowed by JSON decision")
        return 0

    print("probe6 hook: unknown variant " + variant, file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main())
