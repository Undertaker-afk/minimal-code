"""Minimal OpenAI-compatible client for the tnt-flo provider.

Reads baseURL + apiKey from the user's OpenCode config at import time and never
prints the key.
"""
import json
import os
import re
import time
import urllib.error
import urllib.request

CFG_PATH = os.path.join(os.path.expanduser("~"), ".config", "opencode", "opencode.json")


def _load():
    raw = open(CFG_PATH, encoding="utf-8").read()
    try:
        cfg = json.loads(raw)
    except Exception:
        cfg = json.loads(re.sub(r"(?m)^\s*//.*$", "", raw))
    p = cfg["provider"]["tnt-flo"]
    return p["options"]["baseURL"].rstrip("/"), p["options"]["apiKey"], list(p["models"].keys())


BASE, _KEY, MODELS = _load()


def _req(method, path, body=None, timeout=300):
    data = None if body is None else json.dumps(body).encode()
    r = urllib.request.Request(BASE + path, data=data, method=method)
    r.add_header("Authorization", "Bearer " + _KEY)
    r.add_header("Content-Type", "application/json")
    r.add_header("User-Agent", "edit-format-bench/0.1")
    with urllib.request.urlopen(r, timeout=timeout) as resp:
        return json.loads(resp.read().decode("utf-8"))


def chat(model, messages, tools=None, max_tokens=4096, retries=4, **extra):
    body = {"model": model, "messages": messages, "max_tokens": max_tokens, **extra}
    if tools:
        body["tools"] = tools
        body["tool_choice"] = "auto"
    last = None
    for attempt in range(retries):
        t0 = time.time()
        try:
            out = _req("POST", "/chat/completions", body)
            out["_latency"] = time.time() - t0
            return out
        except urllib.error.HTTPError as e:
            msg = e.read().decode("utf-8", "replace")[:500]
            last = f"HTTP {e.code}: {msg}"
            if e.code in (408, 429, 500, 502, 503, 504) or 520 <= e.code <= 529:
                time.sleep(3 * (attempt + 1))
                continue
            break
        except Exception as e:  # noqa: BLE001
            last = f"{type(e).__name__}: {e}"
            time.sleep(3 * (attempt + 1))
    return {"_error": last}


def list_models():
    try:
        return [m.get("id") for m in _req("GET", "/models").get("data", [])]
    except Exception as e:  # noqa: BLE001
        return [f"error: {e}"]
