# Drive the appliance guest console through VMware's localhost VNC server (VMware drops synthetic
# Windows input for the guest). Evidence: D:\Projects\inovacc-appliance\evidence\vnc\<UTC>-<label>\
#   session.jsonl (every step; secrets redacted) + NN-<name>.png captures.
# steps: key:<k>[,<k>...]  type:<text>  secret:<bootstrap|luks>  sleep:<s>  cap:<name>
#        click:<x>,<y>  waitcap:<seconds>,<name> (capture every 5 s for N s, keep the last)
# usage: python -I 22-A_vnc_drive.py <label> <step> [<step> ...]
import ctypes, ctypes.wintypes as wt, datetime, json, os, sys, time
from vncdotool import api

SECRETS = r"D:\Projects\inovacc-appliance\secrets"
ROOT = r"D:\Projects\inovacc-appliance\evidence\vnc"

class BLOB(ctypes.Structure):
    _fields_ = [("cbData", wt.DWORD), ("pbData", ctypes.POINTER(ctypes.c_char))]
def unprotect(data: bytes) -> bytes:
    src = BLOB(len(data), ctypes.cast(ctypes.create_string_buffer(data, len(data)), ctypes.POINTER(ctypes.c_char)))
    out = BLOB()
    if not ctypes.windll.crypt32.CryptUnprotectData(ctypes.byref(src), None, None, None, None, 0, ctypes.byref(out)):
        raise OSError("CryptUnprotectData failed")
    try:
        return ctypes.string_at(out.pbData, out.cbData)
    finally:
        ctypes.windll.kernel32.LocalFree(out.pbData)
def secret(name: str) -> str:
    if name == "vnc":   # PowerShell ConvertFrom-SecureString: hex DPAPI blob of UTF-16LE text
        return unprotect(bytes.fromhex(open(os.path.join(SECRETS, "vnc.dpapi")).read().strip())).decode("utf-16-le")
    return unprotect(open(os.path.join(SECRETS, f"{name}.dpapi"), "rb").read()).decode()

label, steps = sys.argv[1], sys.argv[2:]

# Dead-man switch (operator, 2026-11-25: "if it does not answer within a minute, cancel the operation;
# it always has to give feedback quickly"). A call lives at most DEADLINE seconds (default 60, override
# with a first step `deadline:<s>`, hard cap 120). Past it the process reports where it was and exits 4;
# nothing keeps typing into the guest. Long guest jobs run detached in the guest and are polled.
import threading
DEADLINE = 60.0
if steps and steps[0].startswith("deadline:"):
    DEADLINE = min(120.0, float(steps[0].split(":", 1)[1])); steps = steps[1:]
_progress = {"i": -1, "step": "connect"}
_planned = sum(float(s.split(":", 1)[1].split(",")[0]) for s in steps if s.startswith(("sleep:", "waitcap:")))
if _planned >= DEADLINE:
    sys.exit(f"REFUSED: {_planned:.0f} s of waiting planned in one call, the dead-man limit is {DEADLINE:.0f} s")
def _deadman():
    print(f"DEADMAN: cancelled after {DEADLINE:.0f} s at step {_progress['i']} ({_progress['step']}); "
          f"steps not run: {max(0, len(steps) - _progress['i'] - 1)}", flush=True)
    os._exit(4)
_timer = threading.Timer(DEADLINE, _deadman); _timer.daemon = True; _timer.start()
stamp = datetime.datetime.now(datetime.timezone.utc).strftime("%Y%m%dT%H%M%SZ")
outdir = os.path.join(ROOT, f"{stamp}-{label}")
os.makedirs(outdir, exist_ok=True)
log = open(os.path.join(outdir, "session.jsonl"), "a", encoding="utf-8")
# A VNC session produces no host input, so Windows thinks the machine is idle and turns the host
# display off mid-run (operator bug report 2026-11-25). Tell the host a session is in use: keep the
# system and the display awake for as long as this process lives (released automatically at exit).
ES_CONTINUOUS, ES_SYSTEM_REQUIRED, ES_DISPLAY_REQUIRED = 0x80000000, 0x00000001, 0x00000002
ctypes.windll.kernel32.SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED)
c = api.connect("127.0.0.1::5971", password=secret("vnc"))

KEYMAP = {" ": "space", "-": "minus", "/": "fslash"}
# US-layout shifted symbols -> base key (VMware's VNC keymap does not add Shift by itself)
SHIFTED = dict(zip('~!@#$%^&*()_+{}|:"<>?', "`1234567890-=[]\\;',./"))
# wanted char on a BR-ABNT2 guest -> US char whose key produces it (VMware maps keysyms via a US table)
BR_FROM_US = {"[": "]", "{": "}", "]": "\\", "}": "|", "'": "`", '"': "~", ";": "/", ":": "?"}
for i, step in enumerate(steps):
    kind, _, arg = step.partition(":")
    _progress.update(i=i, step=kind)
    t0 = time.time()
    entry = {"i": i, "at": datetime.datetime.now(datetime.timezone.utc).isoformat(), "step": kind}
    if kind == "key":
        for k in arg.split(","):
            c.keyPress(k); time.sleep(0.15)
        entry["keys"] = arg
    elif kind in ("type", "secret", "brtype", "file"):
        if kind == "file":   # type a host script into the guest as ~/<name> via a quoted heredoc
            body = open(arg, encoding="utf-8").read().replace("\r\n", "\n").expandtabs(4)
            text = f"cat > ~/{os.path.basename(arg)} <<'INOVACC_EOF'\n{body.rstrip(chr(10))}\nINOVACC_EOF\n"
        else:
            text = arg if kind != "secret" else secret(arg)
        if kind == "brtype":   # guest on BR-ABNT2: send the US key that sits where ABNT2 has the char
            text = "".join(BR_FROM_US.get(ch, ch) for ch in text)
        for ch in text:   # uppercase: explicit Shift (VMware's VNC keymap drops implied shift)
            if ch == "\n":
                c.keyPress("enter")
            elif ch.isupper() or ch in SHIFTED:
                c.keyDown("shift"); b = SHIFTED.get(ch, ch.lower()); c.keyPress(KEYMAP.get(b, b)); c.keyUp("shift")
            else:
                c.keyPress(KEYMAP.get(ch, ch))
            time.sleep(0.08 if kind == "secret" else 0.02)
        entry["text"] = (f"<secret {arg}, {len(text)} chars>" if kind == "secret"
                         else f"<file {arg}, {len(text)} chars>" if kind == "file" else arg)
        text = None
    elif kind == "sleep":
        time.sleep(float(arg)); entry["seconds"] = float(arg)
    elif kind == "click":
        x, y = (int(v) for v in arg.split(","))
        c.mouseMove(x, y); time.sleep(0.2); c.mousePress(1); entry["xy"] = [x, y]
    elif kind == "cap":
        path = os.path.join(outdir, f"{i:02d}-{arg}.png"); c.captureScreen(path); entry["image"] = path
    elif kind == "waitcap":
        secs, name = arg.split(",")
        end = time.time() + float(secs)
        path = os.path.join(outdir, f"{i:02d}-{name}.png")
        while time.time() < end:
            c.captureScreen(path); time.sleep(5)
        entry["image"] = path
    else:
        sys.exit(f"unknown step {step}")
    entry["elapsed"] = round(time.time() - t0, 2)
    log.write(json.dumps(entry, ensure_ascii=False) + "\n"); log.flush()
    print(f"[{i:02d}] {kind} {entry.get('keys') or entry.get('text') or entry.get('image') or entry.get('xy') or entry.get('seconds', '')}")
c.disconnect()
print(f"evidence: {outdir}")
