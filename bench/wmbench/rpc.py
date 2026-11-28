"""Minimal daemon RPC client over AF_UNIX on Windows (ctypes + winsock).

Python's socket module has no AF_UNIX on Windows, so this talks to ws2_32
directly. One JSON message per line, same protocol for the Go and Rust daemons.
"""
import ctypes, json, os, time
from ctypes import wintypes

_ws = ctypes.WinDLL("ws2_32", use_last_error=True)
_ws.socket.restype = ctypes.c_size_t
_ws.socket.argtypes = [ctypes.c_int, ctypes.c_int, ctypes.c_int]
_ws.connect.argtypes = [ctypes.c_size_t, ctypes.c_void_p, ctypes.c_int]
_ws.send.argtypes = [ctypes.c_size_t, ctypes.c_char_p, ctypes.c_int, ctypes.c_int]
_ws.recv.argtypes = [ctypes.c_size_t, ctypes.c_char_p, ctypes.c_int, ctypes.c_int]
_ws.closesocket.argtypes = [ctypes.c_size_t]
_wsa = ctypes.create_string_buffer(512)
_ws.WSAStartup(0x0202, _wsa)
INVALID = ctypes.c_size_t(-1).value


class SockaddrUn(ctypes.Structure):
    _fields_ = [("family", ctypes.c_ushort), ("path", ctypes.c_char * 108)]


class RpcError(Exception):
    def __init__(self, err):
        super().__init__(str(err))
        self.err = err


class Rpc:
    def __init__(self, sock_path, kind="gui", name="bench", version="bench", timeout=None):
        s = _ws.socket(1, 1, 0)
        if s == INVALID:
            raise OSError("socket() failed %d" % ctypes.get_last_error())
        addr = SockaddrUn(1, sock_path.encode())
        if _ws.connect(s, ctypes.byref(addr), ctypes.sizeof(addr)) != 0:
            e = ctypes.get_last_error()
            _ws.closesocket(s)
            raise ConnectionError("connect failed %d" % e)
        self.s = s
        self.buf = b""
        self.n = 0
        self.last_bytes = 0
        self.hello = self.call("hello", {"kind": kind, "name": name, "version": version, "token": ""})

    def close(self):
        if self.s is not None:
            _ws.closesocket(self.s)
            self.s = None

    def _readline(self):
        while b"\n" not in self.buf:
            chunk = ctypes.create_string_buffer(65536)
            n = _ws.recv(self.s, chunk, 65536, 0)
            if n <= 0:
                raise ConnectionError("closed")
            self.buf += chunk.raw[:n]
        line, self.buf = self.buf.split(b"\n", 1)
        return line

    def call(self, method, params=None):
        self.n += 1
        i = self.n
        data = (json.dumps({"id": i, "method": method, "params": params if params is not None else {}}) + "\n").encode()
        _ws.send(self.s, data, len(data), 0)
        while True:
            line = self._readline()
            msg = json.loads(line)
            if msg.get("id") == i and ("result" in msg or "error" in msg):
                self.last_bytes = len(line)
                if "error" in msg:
                    raise RpcError(msg["error"])
                return msg.get("result")

    def call_raw_timed(self, method, params=None):
        """Returns (seconds, response line bytes). Parses nothing."""
        self.n += 1
        i = self.n
        data = (json.dumps({"id": i, "method": method, "params": params if params is not None else {}}) + "\n").encode()
        t = time.perf_counter()
        _ws.send(self.s, data, len(data), 0)
        while True:
            line = self._readline()
            if line.startswith(b'{"id":%d,' % i) or b'"id":%d' % i in line[:40]:
                return time.perf_counter() - t, len(line)


def connect_retry(sock_path, deadline_s=30, **kw):
    """Poll until hello succeeds. Returns (Rpc, seconds_spent_not_counting_start)."""
    end = time.perf_counter() + deadline_s
    while True:
        try:
            return Rpc(sock_path, **kw)
        except (ConnectionError, OSError):
            if time.perf_counter() > end:
                raise
            time.sleep(0.001)
