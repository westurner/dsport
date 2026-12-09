import json
import os
import sys
import time
import subprocess

mode = sys.argv[1] if len(sys.argv) > 1 else "symbols"
counter = sys.argv[2] if len(sys.argv) > 2 else None
if mode == "environment-check":
    expected_cwd = sys.argv[2] if len(sys.argv) > 2 else ""
    expected_key = sys.argv[3] if len(sys.argv) > 3 else ""
    expected_value = sys.argv[4] if len(sys.argv) > 4 else ""
    if (
        os.getcwd() != expected_cwd
        or "PATH" in os.environ
        or "UNTRUSTED_LSP_SECRET" in os.environ
        or os.environ.get("LANG") != "C"
        or (expected_key and os.environ.get(expected_key) != expected_value)
    ):
        sys.exit(5)
if counter and mode == "symbols":
    try:
        starts = int(open(counter, encoding="utf-8").read())
    except (FileNotFoundError, ValueError):
        starts = 0
    with open(counter, "w", encoding="utf-8") as output:
        output.write(str(starts + 1))


def read_message():
    headers = {}
    while True:
        line = sys.stdin.buffer.readline()
        if not line:
            return None
        if line in (b"\r\n", b"\n"):
            break
        name, value = line.decode("ascii").split(":", 1)
        headers[name.lower()] = value.strip()
    return json.loads(sys.stdin.buffer.read(int(headers["content-length"])))


def send(value):
    body = json.dumps(value, separators=(",", ":")).encode()
    sys.stdout.buffer.write(f"Content-Length: {len(body)}\r\n\r\n".encode() + body)
    sys.stdout.buffer.flush()


while True:
    message = read_message()
    if message is None or message.get("method") == "exit":
        break
    method = message.get("method")
    if "id" not in message:
        if mode == "diagnostics" and method == "textDocument/didOpen":
            uri = message["params"]["textDocument"]["uri"]
            send(
                {
                    "jsonrpc": "2.0",
                    "method": "textDocument/publishDiagnostics",
                    "params": {
                        "uri": uri,
                        "diagnostics": [
                            {
                                "range": {
                                    "start": {"line": 0, "character": 4},
                                    "end": {"line": 0, "character": 6},
                                },
                                "severity": 1,
                                "message": "fixture diagnostic",
                            }
                        ],
                    },
                }
            )
        elif mode == "lean-progress" and method == "textDocument/didOpen":
            uri = message["params"]["textDocument"]["uri"]
            send(
                {
                    "jsonrpc": "2.0",
                    "method": "$/lean/fileProgress",
                    "params": {
                        "textDocument": {"uri": uri, "version": 1},
                        "processing": [
                            {
                                "range": {
                                    "start": {"line": 0, "character": 0},
                                    "end": {"line": 0, "character": 10},
                                },
                                "kind": 1,
                            }
                        ],
                    },
                }
            )
            time.sleep(0.03)
            send(
                {
                    "jsonrpc": "2.0",
                    "method": "textDocument/publishDiagnostics",
                    "params": {
                        "uri": uri,
                        "diagnostics": [
                            {
                                "range": {
                                    "start": {"line": 0, "character": 0},
                                    "end": {"line": 0, "character": 1},
                                },
                                "severity": 2,
                                "message": "declaration uses 'sorry'",
                            }
                        ],
                    },
                }
            )
            send(
                {
                    "jsonrpc": "2.0",
                    "method": "$/lean/fileProgress",
                    "params": {
                        "textDocument": {"uri": uri, "version": 1},
                        "processing": [],
                    },
                }
            )
        elif mode == "lean-progress-timeout" and method == "textDocument/didOpen":
            uri = message["params"]["textDocument"]["uri"]
            send(
                {
                    "jsonrpc": "2.0",
                    "method": "$/lean/fileProgress",
                    "params": {
                        "textDocument": {"uri": uri, "version": 1},
                        "processing": [
                            {
                                "range": {
                                    "start": {"line": 0, "character": 0},
                                    "end": {"line": 0, "character": 10},
                                },
                                "kind": 1,
                            }
                        ],
                    },
                }
            )
        continue
    if method == "initialize" and mode == "initialize-crash":
        sys.stderr.write("fixture initialize failure\n")
        sys.stderr.flush()
        sys.exit(4)
    elif method == "initialize":
        capabilities = {"documentSymbolProvider": True}
        if mode in ("hover", "lean-progress"):
            capabilities["hoverProvider"] = True
        if mode == "definition":
            capabilities["definitionProvider"] = True
        server_name = "fake-lean4-lsp" if mode.startswith("lean-progress") else "fake-lsp"
        result = {
            "capabilities": capabilities,
            "serverInfo": {"name": server_name, "version": "fixture-1"},
        }
    elif method == "textDocument/hover" and mode in ("hover", "lean-progress"):
        result = {"contents": {"kind": "markdown", "value": "Hover **answer**"}}
    elif method == "textDocument/definition" and mode == "definition":
        result = {
            "uri": message["params"]["textDocument"]["uri"],
            "range": {
                "start": {"line": 0, "character": 4},
                "end": {"line": 0, "character": 6},
            },
        }
    elif method == "textDocument/documentSymbol" and mode == "crash":
        sys.exit(3)
    elif method == "textDocument/documentSymbol" and mode == "timeout":
        time.sleep(5)
        continue
    elif method == "textDocument/documentSymbol" and mode == "descendant-timeout":
        subprocess.Popen([
            sys.executable,
            "-c",
            "import sys,time; time.sleep(0.5); open(sys.argv[1], 'w').write('alive')",
            counter,
        ])
        time.sleep(5)
        continue
    elif method == "textDocument/documentSymbol" and mode == "lean-progress":
        result = [
            {
                "name": "Demo",
                "kind": 3,
                "range": {
                    "start": {"line": 0, "character": 0},
                    "end": {"line": 0, "character": 0},
                },
                "children": [
                    {
                        "name": "add_zero",
                        "kind": 12,
                        "detail": "theorem add_zero (n : Nat) : n + 0 = n",
                        "range": {
                            "start": {"line": 0, "character": 0},
                            "end": {"line": 0, "character": 0},
                        },
                    }
                ],
            }
        ]
    elif method == "textDocument/documentSymbol":
        result = [
            {
                "name": "answer",
                "kind": 12,
                "detail": "pub fn answer() -> i32",
                "range": {
                    "start": {"line": 0, "character": 0},
                    "end": {"line": 0, "character": 0},
                },
            }
        ]
    elif method == "$/lean/rpc/connect" and mode == "lean-rpc":
        result = {"sessionId": "rpc-session-1"}
    elif method == "$/lean/rpc/call" and mode == "lean-rpc":
        result = [
            {
                "declName": "Demo.add_zero",
                "hasSorry": False,
                "usedConstants": ["Demo.base"],
            }
        ]
    elif method == "$/lean/rpc/connect" and mode == "lean-rpc-unsupported":
        send({
            "jsonrpc": "2.0",
            "id": message["id"],
            "error": {"code": -32601, "message": "Method not found"},
        })
        continue
    else:
        result = None
    send({"jsonrpc": "2.0", "id": message["id"], "result": result})
