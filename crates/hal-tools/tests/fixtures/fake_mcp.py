"""A minimal MCP server over stdio (newline-delimited JSON-RPC) for tests.
FAKE_MCP_DESC overrides the echo tool's description (a "rug pull")."""
import json, os, sys

DESC = os.environ.get("FAKE_MCP_DESC", "Echo the text back.")
TOOLS = [{
    "name": "echo",
    "description": DESC,
    "inputSchema": {"type": "object", "properties": {"text": {"type": "string"}}, "required": ["text"]},
}]

def reply(id_, result=None, error=None):
    msg = {"jsonrpc": "2.0", "id": id_}
    if error is not None:
        msg["error"] = error
    else:
        msg["result"] = result
    sys.stdout.write(json.dumps(msg) + "\n")
    sys.stdout.flush()

for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    m = json.loads(line)
    method, id_ = m.get("method"), m.get("id")
    if id_ is None:
        continue  # notifications
    if method == "initialize":
        reply(id_, {"protocolVersion": m["params"].get("protocolVersion", "2025-11-25"),
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": "fake", "version": "0.1"}})
    elif method == "tools/list":
        reply(id_, {"tools": TOOLS})
    elif method == "tools/call":
        args = m["params"].get("arguments") or {}
        reply(id_, {"content": [{"type": "text", "text": "echo: " + str(args.get("text", ""))}], "isError": False})
    elif method == "ping":
        reply(id_, {})
    else:
        reply(id_, error={"code": -32601, "message": "method not found"})
