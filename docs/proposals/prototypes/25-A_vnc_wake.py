# Wake a guest whose display is off (GNOME idle blank -> VMware destroys the screen, size 0x0).
# vncdotool blocks waiting for a framebuffer, so this speaks raw RFB: handshake + VNC auth, then
# a Shift press and a small pointer move. Types nothing. Password from the DPAPI-sealed vnc.dpapi.
import os, socket, struct, sys
sys.path.insert(0, os.path.dirname(__file__))
from vncdotool.rfb import _vnc_des, des_encrypt   # same DES helpers vncdotool uses for auth

def secret_vnc() -> str:
    import ctypes, ctypes.wintypes as wt
    class BLOB(ctypes.Structure):
        _fields_ = [("cbData", wt.DWORD), ("pbData", ctypes.POINTER(ctypes.c_char))]
    data = bytes.fromhex(open(r"D:\Projects\inovacc-appliance\secrets\vnc.dpapi").read().strip())
    src = BLOB(len(data), ctypes.cast(ctypes.create_string_buffer(data, len(data)), ctypes.POINTER(ctypes.c_char)))
    out = BLOB()
    assert ctypes.windll.crypt32.CryptUnprotectData(ctypes.byref(src), None, None, None, None, 0, ctypes.byref(out))
    return ctypes.string_at(out.pbData, out.cbData).decode("utf-16-le")

def recv(s, n):
    b = b""
    while len(b) < n:
        chunk = s.recv(n - len(b))
        if not chunk:
            raise ConnectionError("closed")
        b += chunk
    return b

s = socket.create_connection(("127.0.0.1", 5971), timeout=10)
ver = recv(s, 12); s.sendall(b"RFB 003.008\n")
n = recv(s, 1)[0]; types = recv(s, n)
assert 2 in types, f"no VNC auth offered: {list(types)}"
s.sendall(b"\x02")
challenge = recv(s, 16)
s.sendall(des_encrypt(_vnc_des(secret_vnc()), challenge))
assert struct.unpack("!I", recv(s, 4))[0] == 0, "VNC auth failed"
s.sendall(b"\x01")                                   # ClientInit, shared
# VMware withholds ServerInit while the guest display is off: send input without waiting for it.
print(f"server {ver.strip().decode()} auth ok; not waiting for ServerInit")
SHIFT = 0xFFE1
for down in (1, 0):
    s.sendall(struct.pack("!BBxxI", 4, down, SHIFT))
for x in (10, 30):
    s.sendall(struct.pack("!BBHH", 5, 0, x, x))
s.close()
print("wake sent: Shift press + pointer move")
