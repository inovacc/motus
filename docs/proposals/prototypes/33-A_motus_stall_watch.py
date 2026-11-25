# Stall watchdog prototype for Motus (operator request 2026-11-25): "know when the last 10 images
# had no change at all - it is stopped - instead of waiting forever", taking into account parts that
# always move (the clock in the corner, a blinking cursor).
# Captures a screen region through Motus (screen_capture over MCP stdio), compares consecutive frames
# pixel by pixel, and declares STALLED when N frames in a row are identical outside the ignored areas.
#
# usage: python -I 33-A_motus_stall_watch.py [--region x,y,w,h] [--frames 10] [--interval 3]
#            [--tolerance 0] [--ignore x,y,w,h]... [--no-auto-ignore] [--insist] [--max-minutes 30]
#        python -I 33-A_motus_stall_watch.py --compare a.png b.png      (comparator check)
#        python -I 33-A_motus_stall_watch.py --selftest                 (synthetic clock / real change)
#   --tolerance       fraction of pixels allowed to differ and still count as "no change" (0 = identical)
#   --ignore          area to leave out, in coordinates of the captured region; repeatable
#   auto-ignore (on)  a change that is SMALL (bounding box <= 0.5 % of the frame) and comes back in the
#                     SAME place is a ticker (clock, cursor): after its 2nd appearance it is masked and
#                     reported; a change anywhere else still counts as movement
#   --insist          persistent mode: keep watching; alert on every stall, re-arm when the screen moves
# Exit: 0 moving, 3 stalled (one-shot), 2 usage/capture error.
# Evidence: D:\Projects\inovacc-appliance\evidence\motus\<UTC>-stall-watch\ (stall.jsonl + the stalled frame)
import argparse, base64, ctypes, datetime, io, json, os, subprocess, sys, time
from PIL import Image, ImageChops, ImageDraw

TICKER_MAX_AREA = 0.005     # a ticker's bounding box is at most 0.5 % of the frame
TICKER_SEEN = 2             # appearances in the same place before it is masked
PAD = 6                     # pixels added around a learned ticker

def change_map(a, b, masks):
    """Binary image of pixels whose grey level differs by more than 8/255, with masked boxes blanked."""
    d = ImageChops.difference(a.convert("L"), b.convert("L")).point(lambda v: 255 if v > 8 else 0)
    if masks:
        draw = ImageDraw.Draw(d)
        for (x0, y0, x1, y1) in masks:
            draw.rectangle((x0, y0, x1, y1), fill=0)
    return d

def diff_fraction(a, b, masks=()):
    if a.size != b.size:
        return 1.0
    return change_map(a, b, masks).histogram()[255] / (a.size[0] * a.size[1])

class Watch:
    """Feed frames in order; returns a list of (event, details) for each frame."""
    def __init__(self, frames=10, tolerance=0.0, masks=(), auto=True):
        self.frames, self.tolerance, self.auto = frames, tolerance, auto
        self.masks = list(masks); self.prev = None; self.same = 0; self.stalled = False
        self.candidates = {}        # coarse box -> times seen
    def feed(self, img):
        ev = []
        if self.prev is None or self.prev.size != img.size:
            self.prev, self.same = img, 1
            return ev
        cm = change_map(self.prev, img, self.masks)
        changed = cm.histogram()[255]
        frac = changed / (img.size[0] * img.size[1])
        self.prev = img
        if frac <= self.tolerance:
            self.same += 1
        else:
            box = cm.getbbox()
            area = ((box[2] - box[0]) * (box[3] - box[1])) / (img.size[0] * img.size[1])
            if self.auto and area <= TICKER_MAX_AREA:
                key = tuple(v // 16 for v in box)                      # same place, 16 px grid
                self.candidates[key] = self.candidates.get(key, 0) + 1
                if self.candidates[key] >= TICKER_SEEN:
                    m = (max(0, box[0] - PAD), max(0, box[1] - PAD), box[2] + PAD, box[3] + PAD)
                    self.masks.append(m)
                    ev.append(("ticker-ignored", {"box": list(m), "area_pct": round(area * 100, 3)}))
                    self.same += 1                                      # it was the ticker, not movement
                    return ev + self._check(img)
            if self.stalled:
                ev.append(("moving-again", {"diff": round(frac, 6)}))
            else:
                ev.append(("moving", {"diff": round(frac, 6), "box": list(box)}))
            self.same, self.stalled = 1, False
        return ev + self._check(img)
    def _check(self, img):
        if self.same >= self.frames and not self.stalled:
            self.stalled = True
            return [("STALLED", {"identical_frames": self.same, "ignored_areas": len(self.masks)})]
        return []

ap = argparse.ArgumentParser()
ap.add_argument("--region", default="0,130,1920,860")
ap.add_argument("--frames", type=int, default=10)
ap.add_argument("--interval", type=float, default=3.0)
ap.add_argument("--tolerance", type=float, default=0.0)
ap.add_argument("--ignore", action="append", default=[])
ap.add_argument("--no-auto-ignore", action="store_true")
ap.add_argument("--insist", action="store_true")
ap.add_argument("--max-minutes", type=float, default=30.0)
ap.add_argument("--compare", nargs=2)
ap.add_argument("--selftest", action="store_true")
a = ap.parse_args()
masks = []
for spec in a.ignore:
    ix, iy, iw, ih = (int(v) for v in spec.split(","))
    masks.append((ix, iy, ix + iw, iy + ih))

if a.compare:
    f = diff_fraction(Image.open(a.compare[0]), Image.open(a.compare[1]), masks)
    print(f"diff fraction {f:.6f} -> {'no change' if f <= a.tolerance else 'CHANGED'}")
    sys.exit(0)

if a.selftest:
    def frame(clock, extra=False):
        im = Image.new("RGB", (1280, 720), (30, 10, 30)); d = ImageDraw.Draw(im)
        d.rectangle((400, 300, 880, 340), fill=(60, 60, 60))                      # a static prompt
        d.text((1200, 8), clock, fill=(255, 255, 255))                            # the clock in the corner
        if extra:
            d.rectangle((100, 100, 700, 600), fill=(200, 200, 200))               # real content change
        return im
    def run(title, frames, **kw):
        w = Watch(frames=10, **kw); out = []
        for i, im in enumerate(frames):
            for e, det in w.feed(im):
                out.append(f"frame {i:02d} {e} {json.dumps(det)}")
        print(f"[{title}] -> " + ("; ".join(out) if out else "no event"))
        return [o.split()[2] for o in out]
    ticking = [frame(f"18:{m:02d}") for m in range(30) for _ in (0,)]
    r1 = run("clock ticks every frame, auto-ignore on", ticking)
    r2 = run("clock ticks every frame, auto-ignore OFF", ticking, auto=False)
    r3 = run("clock ticks, then the screen really changes at frame 20", [frame(f"18:{m:02d}", extra=(m >= 20)) for m in range(30)])
    r4 = run("static screen, explicit --ignore over the clock", ticking, auto=False, masks=[(1180, 0, 1280, 30)])
    ok = ("STALLED" in r1 and "ticker-ignored" in r1 and "STALLED" not in r2
          and r3.count("STALLED") >= 1 and "moving-again" in r3 and "STALLED" in r4)
    print("SELFTEST " + ("ok" if ok else "FAILED"))
    sys.exit(0 if ok else 1)

x, y, w, h = (int(v) for v in a.region.split(","))
stamp = datetime.datetime.now(datetime.timezone.utc).strftime("%Y%m%dT%H%M%SZ")
outdir = os.path.join(r"D:\Projects\inovacc-appliance\evidence\motus", f"{stamp}-stall-watch")
os.makedirs(outdir, exist_ok=True)
log = open(os.path.join(outdir, "stall.jsonl"), "a", encoding="utf-8")

exe = os.path.join(os.environ["LOCALAPPDATA"], "motus", "bin", "motus.exe")
p = subprocess.Popen([exe, "mcp", "stdio"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                     stderr=subprocess.DEVNULL, text=True, encoding="utf-8")
nid = 0
def rpc(method, params=None):
    global nid
    nid += 1
    p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": nid, "method": method, "params": params or {}}) + "\n")
    p.stdin.flush()
    while True:
        msg = json.loads(p.stdout.readline())
        if msg.get("id") == nid:
            return msg
rpc("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "stall-watch", "version": "0"}})
p.stdin.write(json.dumps({"jsonrpc": "2.0", "method": "notifications/initialized"}) + "\n"); p.stdin.flush()

def capture():
    r = rpc("tools/call", {"name": "screen_capture", "arguments": {"region": {"x": x, "y": y, "width": w, "height": h}}})
    for c in r.get("result", {}).get("content", []):
        if c["type"] == "image":
            return Image.open(io.BytesIO(base64.b64decode(c["data"]))).copy()
    sys.exit(f"capture failed: {json.dumps(r)[:300]}")

def record(event, **kw):
    e = {"at": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"), "event": event, **kw}
    log.write(json.dumps(e) + "\n"); log.flush()
    print(json.dumps(e))

watch = Watch(frames=a.frames, tolerance=a.tolerance, masks=masks, auto=not a.no_auto_ignore)
record("start", region=a.region, frames=a.frames, interval=a.interval, tolerance=a.tolerance,
       ignore=a.ignore, auto_ignore=not a.no_auto_ignore, insist=a.insist)
deadline = time.time() + a.max_minutes * 60
rc = 0; done = False
watch.feed(capture())
while time.time() < deadline and not done:
    time.sleep(a.interval)
    img = capture()
    for event, det in watch.feed(img):
        if event == "STALLED":
            path = os.path.join(outdir, f"stalled-{datetime.datetime.now(datetime.timezone.utc).strftime('%H%M%SZ')}.png")
            img.save(path); det = {**det, "seconds": round(det["identical_frames"] * a.interval), "frame": path}
            ctypes.windll.user32.MessageBeep(0x30)          # audible alert on the host
            rc = 3
            done = not a.insist
        elif event == "moving" and not a.insist:
            rc = 0; done = True
        record(event, **det)
p.stdin.close()
try:
    p.wait(timeout=10)
except subprocess.TimeoutExpired:
    p.kill()
print(f"evidence: {outdir}")
sys.exit(rc)
