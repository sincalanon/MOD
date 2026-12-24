#!/usr/bin/env python3
"""Static check: every invoke("cmd", {args}) in ui/*.js must match a registered
#[tauri::command] with the same arguments (Tauri 2 converts snake_case Rust
parameters to camelCase on the JS side). Also checks that every registered
command exists and that event names listened to in the UI are emitted in Rust.
Exit code 1 on any mismatch."""
import re, sys, pathlib
ROOT = pathlib.Path(__file__).resolve().parent.parent
UI = ROOT / "ui"; SRC = ROOT / "src"
INJECTED = {"app", "app_handle", "window", "webview", "state", "request"}

def camel(s):
    p = s.split("_"); return p[0] + "".join(x[:1].upper() + x[1:] for x in p[1:])

def rust_commands():
    cmds = {}
    for f in SRC.rglob("*.rs"):
        t = f.read_text(encoding="utf-8")
        for m in re.finditer(r"#\[tauri::command[^\]]*\]\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+(\w+)\s*(?:<[^>]*>)?\s*\(", t):
            name = m.group(1); i = m.end(); depth = 1; j = i
            while depth and j < len(t):
                depth += {"(": 1, ")": -1}.get(t[j], 0); j += 1
            params = t[i:j - 1]
            args, depth, cur = [], 0, ""
            for ch in params:
                if ch in "<([": depth += 1
                if ch in ">)]": depth -= 1
                if ch == "," and depth == 0: args.append(cur); cur = ""
                else: cur += ch
            args.append(cur)
            out = []
            for a in args:
                a = a.strip()
                if not a or ":" not in a: continue
                pname, ty = a.split(":", 1); pname = re.sub(r"^mut\s+", "", pname.strip()); ty = ty.strip()
                if pname.startswith("_") or pname in INJECTED and re.match(r"(AppHandle|State|Window|WebviewWindow|Webview|tauri::)", ty): continue
                if re.match(r"(tauri::)?(AppHandle|State<|Window|WebviewWindow|Webview|ipc::Request)", ty): continue
                out.append((camel(pname), ty.startswith("Option<")))
            cmds[name] = (f.relative_to(ROOT), out)
    return cmds

def registered():
    t = (SRC / "bin" / "desktop.rs").read_text(encoding="utf-8")
    m = re.search(r"generate_handler!\[(.*?)\]\)", t, re.S)
    return {x.strip().split("::")[-1] for x in m.group(1).replace("\n", ",").split(",") if x.strip()}

def js_calls():
    calls = []
    for f in sorted(UI.glob("*.js")):
        if f.name.endswith(".test.js"): continue
        t = f.read_text(encoding="utf-8")
        for m in re.finditer(r"invoke\(\s*[\"'](\w+)[\"']\s*(,\s*\{)?", t):
            keys = None
            if m.group(2):
                i = m.end(); depth = 1; j = i
                while depth and j < len(t):
                    depth += {"{": 1, "}": -1}.get(t[j], 0); j += 1
                body = t[i:j - 1]
                # top-level keys only
                keys, d, tok = [], 0, ""
                for ch in body + ",":
                    if ch in "{[(": d += 1
                    if ch in "}])": d -= 1
                    if ch == "," and d == 0:
                        tok = tok.strip()
                        if tok.startswith("..."): keys.append("...")
                        elif tok:
                            k = re.match(r"[\"']?(\w+)[\"']?\s*(:|$)", tok)
                            if k: keys.append(k.group(1))
                        tok = ""
                    else: tok += ch
            line = t.count("\n", 0, m.start()) + 1
            calls.append((f.name, line, m.group(1), keys))
    return calls

def main():
    cmds, reg, errors = rust_commands(), registered(), []
    for r in sorted(reg):
        if r not in cmds: errors.append(f"registered but no #[tauri::command] fn: {r}")
    for f, line, name, keys in js_calls():
        where = f"ui/{f}:{line} invoke('{name}')"
        if name not in cmds: errors.append(f"{where}: no #[tauri::command] named {name}"); continue
        if name not in reg: errors.append(f"{where}: command {name} not registered in generate_handler!"); continue
        if keys is None:
            req = [a for a, opt in cmds[name][1] if not opt]
            if req: errors.append(f"{where}: missing required args {req}")
            continue
        if "..." in keys: continue
        params = dict(cmds[name][1])
        for k in keys:
            if k not in params: errors.append(f"{where}: unknown arg '{k}' (Rust expects {list(params)})")
        for p, opt in cmds[name][1]:
            if not opt and p not in keys: errors.append(f"{where}: missing required arg '{p}'")
    # events
    emitted = set()
    for f in SRC.rglob("*.rs"):
        emitted |= set(re.findall(r"\.emit\(\s*\"([\w:-]+)\"", f.read_text(encoding="utf-8")))
    for f in UI.glob("*.js"):
        for m in re.finditer(r"listen\(\s*[\"']([\w:/-]+)[\"']", f.read_text(encoding="utf-8")):
            ev = m.group(1)
            if not ev.startswith("tauri://") and ev not in emitted: errors.append(f"ui/{f.name}: listens to '{ev}' but Rust never emits it")
    n = len(js_calls())
    if errors:
        print("\n".join(errors)); print(f"FAIL: {len(errors)} problem(s) in {n} invoke() calls"); sys.exit(1)
    print(f"OK: {n} invoke() calls match {len(reg)} registered commands")

if __name__ == "__main__":
    main()
