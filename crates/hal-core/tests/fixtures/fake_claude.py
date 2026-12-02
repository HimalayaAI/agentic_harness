"""Stands in for `claude -p --input-format/--output-format stream-json`.
Records its argv and env in $CLAUDE_CONFIG_DIR/argv.json, asks the host
about a Bash call and a Read call, and reports a result."""
import json, os, sys

def out(m):
    sys.stdout.write(json.dumps(m) + "\n"); sys.stdout.flush()

cfg = os.environ["CLAUDE_CONFIG_DIR"]
with open(os.path.join(cfg, "argv.json"), "w") as f:
    json.dump({"argv": sys.argv[1:], "base_url": os.environ.get("ANTHROPIC_BASE_URL"),
               "api_key_set": "ANTHROPIC_API_KEY" in os.environ}, f)

user = json.loads(sys.stdin.readline())
out({"type": "system", "subtype": "init", "session_id": "cc-123", "tools": ["Bash", "Read"]})
out({"type": "stream_event", "event": {"type": "content_block_delta", "index": 0,
     "delta": {"type": "text_delta", "text": "Cleaning up. "}}})

def ask(rid, tool, inp, tu):
    out({"type": "assistant", "message": {"role": "assistant", "content": [
        {"type": "tool_use", "id": tu, "name": tool, "input": inp}]}})
    out({"type": "control_request", "request_id": rid,
         "request": {"subtype": "can_use_tool", "tool_name": tool, "input": inp}})
    resp = json.loads(sys.stdin.readline())
    r = resp["response"]["response"]
    ok = r.get("behavior") == "allow"
    out({"type": "user", "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": tu,
         "content": "ran" if ok else "denied: " + r.get("message", ""), "is_error": not ok}]}})
    return ok

bash_ok = ask("r1", "Bash", {"command": "rm -rf build"}, "tu1")
read_ok = ask("r2", "Read", {"file_path": "README.md"}, "tu2")
text = "Done: bash %s, read %s. You said: %s" % (
    "ran" if bash_ok else "denied", "ran" if read_ok else "denied", user["message"]["content"][0]["text"])
out({"type": "assistant", "message": {"role": "assistant", "content": [{"type": "text", "text": text}]}})
out({"type": "result", "subtype": "success", "is_error": False, "total_cost_usd": 0.0123,
     "usage": {"input_tokens": 100, "output_tokens": 20}, "result": text, "session_id": "cc-123"})
sys.stdin.read()  # wait for the host to close our input
