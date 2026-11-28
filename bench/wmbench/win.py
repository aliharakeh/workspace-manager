"""Win32 helpers via ctypes: process trees, memory/CPU, windows, screenshots, input."""
import ctypes, time
from ctypes import wintypes as W

import numpy as np

k32 = ctypes.WinDLL("kernel32", use_last_error=True)
u32 = ctypes.WinDLL("user32", use_last_error=True)
g32 = ctypes.WinDLL("gdi32", use_last_error=True)
psapi = ctypes.WinDLL("psapi", use_last_error=True)

try:
    ctypes.WinDLL("shcore").SetProcessDpiAwareness(2)
except Exception:
    try:
        u32.SetProcessDPIAware()
    except Exception:
        pass

k32.OpenProcess.restype = W.HANDLE
k32.OpenProcess.argtypes = [W.DWORD, W.BOOL, W.DWORD]
k32.CloseHandle.argtypes = [W.HANDLE]
k32.GetProcessTimes.argtypes = [W.HANDLE, ctypes.POINTER(W.FILETIME), ctypes.POINTER(W.FILETIME),
                                ctypes.POINTER(W.FILETIME), ctypes.POINTER(W.FILETIME)]
psapi.GetProcessMemoryInfo.argtypes = [W.HANDLE, ctypes.c_void_p, W.DWORD]
u32.GetDC.restype = W.HDC
u32.GetDC.argtypes = [W.HWND]
u32.ReleaseDC.argtypes = [W.HWND, W.HDC]
g32.CreateCompatibleDC.restype = W.HDC
g32.CreateCompatibleDC.argtypes = [W.HDC]
g32.CreateCompatibleBitmap.restype = W.HBITMAP
g32.CreateCompatibleBitmap.argtypes = [W.HDC, ctypes.c_int, ctypes.c_int]
g32.SelectObject.restype = W.HGDIOBJ
g32.SelectObject.argtypes = [W.HDC, W.HGDIOBJ]
g32.BitBlt.argtypes = [W.HDC, ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_int, W.HDC,
                       ctypes.c_int, ctypes.c_int, W.DWORD]
g32.GetDIBits.argtypes = [W.HDC, W.HBITMAP, W.UINT, W.UINT, ctypes.c_void_p, ctypes.c_void_p, W.UINT]
g32.DeleteObject.argtypes = [W.HGDIOBJ]
g32.DeleteDC.argtypes = [W.HDC]
u32.GetWindowThreadProcessId.argtypes = [W.HWND, ctypes.POINTER(W.DWORD)]
u32.IsWindowVisible.argtypes = [W.HWND]
u32.GetWindowRect.argtypes = [W.HWND, ctypes.POINTER(W.RECT)]
u32.GetClientRect.argtypes = [W.HWND, ctypes.POINTER(W.RECT)]
u32.ClientToScreen.argtypes = [W.HWND, ctypes.POINTER(W.POINT)]
u32.SetWindowPos.argtypes = [W.HWND, W.HWND, ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_int, W.UINT]
u32.SetForegroundWindow.argtypes = [W.HWND]
u32.GetWindowTextW.argtypes = [W.HWND, W.LPWSTR, ctypes.c_int]
u32.GetClassNameW.argtypes = [W.HWND, W.LPWSTR, ctypes.c_int]
u32.PostMessageW.argtypes = [W.HWND, W.UINT, W.WPARAM, W.LPARAM]
u32.IsIconic.argtypes = [W.HWND]
u32.ShowWindow.argtypes = [W.HWND, ctypes.c_int]

PROCESS_QUERY_LIMITED = 0x1000
TH32CS_SNAPPROCESS = 2


class PROCESSENTRY32W(ctypes.Structure):
    _fields_ = [("dwSize", W.DWORD), ("cntUsage", W.DWORD), ("th32ProcessID", W.DWORD),
                ("th32DefaultHeapID", ctypes.c_size_t), ("th32ModuleID", W.DWORD), ("cntThreads", W.DWORD),
                ("th32ParentProcessID", W.DWORD), ("pcPriClassBase", W.LONG), ("dwFlags", W.DWORD),
                ("szExeFile", W.WCHAR * 260)]


class PMC(ctypes.Structure):
    _fields_ = [("cb", W.DWORD), ("PageFaultCount", W.DWORD), ("PeakWorkingSetSize", ctypes.c_size_t),
                ("WorkingSetSize", ctypes.c_size_t), ("QuotaPeakPagedPoolUsage", ctypes.c_size_t),
                ("QuotaPagedPoolUsage", ctypes.c_size_t), ("QuotaPeakNonPagedPoolUsage", ctypes.c_size_t),
                ("QuotaNonPagedPoolUsage", ctypes.c_size_t), ("PagefileUsage", ctypes.c_size_t),
                ("PeakPagefileUsage", ctypes.c_size_t), ("PrivateUsage", ctypes.c_size_t)]


def process_table():
    """{pid: (ppid, exe_name)} for every process."""
    snap = k32.CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)
    pe = PROCESSENTRY32W()
    pe.dwSize = ctypes.sizeof(pe)
    out = {}
    ok = k32.Process32FirstW(snap, ctypes.byref(pe))
    while ok:
        out[pe.th32ProcessID] = (pe.th32ParentProcessID, pe.szExeFile)
        ok = k32.Process32NextW(snap, ctypes.byref(pe))
    k32.CloseHandle(snap)
    return out


k32.CreateToolhelp32Snapshot.restype = W.HANDLE


def tree(root_pid, table=None):
    """root + all descendants (by parent pid; reparented orphans are lost)."""
    table = table or process_table()
    kids = {}
    for pid, (ppid, _) in table.items():
        kids.setdefault(ppid, []).append(pid)
    out, stack = [], [root_pid]
    while stack:
        p = stack.pop()
        if p in table or p == root_pid:
            out.append(p)
        stack.extend(kids.get(p, []))
    return out


def mem(pid):
    """(working_set_bytes, private_bytes) or None."""
    h = k32.OpenProcess(PROCESS_QUERY_LIMITED, False, pid)
    if not h:
        return None
    try:
        pmc = PMC()
        pmc.cb = ctypes.sizeof(pmc)
        if not psapi.GetProcessMemoryInfo(h, ctypes.byref(pmc), pmc.cb):
            return None
        return pmc.WorkingSetSize, pmc.PrivateUsage
    finally:
        k32.CloseHandle(h)


def cpu_seconds(pid):
    h = k32.OpenProcess(PROCESS_QUERY_LIMITED, False, pid)
    if not h:
        return None
    try:
        c, e, k, u = W.FILETIME(), W.FILETIME(), W.FILETIME(), W.FILETIME()
        if not k32.GetProcessTimes(h, ctypes.byref(c), ctypes.byref(e), ctypes.byref(k), ctypes.byref(u)):
            return None
        f = lambda t: ((t.dwHighDateTime << 32) | t.dwLowDateTime) / 1e7
        return f(k) + f(u)
    finally:
        k32.CloseHandle(h)


def tree_mem(root_pids, exclude=()):
    """Sums working set and private bytes over the trees of root_pids (minus the
    trees of `exclude`). Returns (ws, private, nprocs, per_process)."""
    table = process_table()
    pids = []
    for r in root_pids:
        pids += tree(r, table)
    if exclude:
        ex = set()
        for e in exclude:
            ex.update(tree(e, table))
        pids = [p for p in pids if p not in ex]
    ws = priv = 0
    per = {}
    for p in set(pids):
        m = mem(p)
        if m:
            ws += m[0]
            priv += m[1]
            per[p] = (table.get(p, (0, "?"))[1], m[0], m[1])
    return ws, priv, len(per), per


def tree_cpu(root_pids, exclude=()):
    table = process_table()
    pids = set()
    for r in root_pids:
        pids.update(tree(r, table))
    for e in exclude:
        pids -= set(tree(e, table))
    tot = 0.0
    for p in pids:
        c = cpu_seconds(p)
        if c:
            tot += c
    return tot


# ---- windows ---------------------------------------------------------------
WNDENUMPROC = ctypes.WINFUNCTYPE(W.BOOL, W.HWND, W.LPARAM)
u32.EnumWindows.argtypes = [WNDENUMPROC, W.LPARAM]


def windows_of(pids):
    """Top-level windows owned by any pid in `pids`: [(hwnd, pid, visible, w, h, title, cls)]"""
    pids = set(pids)
    found = []

    def cb(hwnd, _):
        pid = W.DWORD()
        u32.GetWindowThreadProcessId(hwnd, ctypes.byref(pid))
        if pid.value in pids:
            r = W.RECT()
            u32.GetWindowRect(hwnd, ctypes.byref(r))
            t = ctypes.create_unicode_buffer(256)
            u32.GetWindowTextW(hwnd, t, 256)
            c = ctypes.create_unicode_buffer(256)
            u32.GetClassNameW(hwnd, c, 256)
            found.append((hwnd, pid.value, bool(u32.IsWindowVisible(hwnd)), r.right - r.left, r.bottom - r.top,
                          t.value, c.value))
        return True

    u32.EnumWindows(WNDENUMPROC(cb), 0)
    return found


def main_window(pids, min_w=400, min_h=300):
    for hwnd, pid, vis, w, h, title, cls in windows_of(pids):
        if vis and w >= min_w and h >= min_h:
            return hwnd
    return None


def client_rect(hwnd):
    r = W.RECT()
    u32.GetClientRect(hwnd, ctypes.byref(r))
    p = W.POINT(0, 0)
    u32.ClientToScreen(hwnd, ctypes.byref(p))
    return p.x, p.y, r.right, r.bottom


def place(hwnd, x=20, y=20, w=1280, h=860):
    HWND_TOPMOST = W.HWND(-1)
    if u32.IsIconic(hwnd):
        u32.ShowWindow(hwnd, 9)
    u32.SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, 0x0040)
    u32.SetForegroundWindow(hwnd)


class BITMAPINFOHEADER(ctypes.Structure):
    _fields_ = [("biSize", W.DWORD), ("biWidth", W.LONG), ("biHeight", W.LONG), ("biPlanes", W.WORD),
                ("biBitCount", W.WORD), ("biCompression", W.DWORD), ("biSizeImage", W.DWORD),
                ("biXPelsPerMeter", W.LONG), ("biYPelsPerMeter", W.LONG), ("biClrUsed", W.DWORD),
                ("biClrImportant", W.DWORD)]


class Grabber:
    """Screen BitBlt of a fixed rectangle into numpy (H, W, 4) BGRA."""

    def __init__(self, x, y, w, h):
        self.x, self.y, self.w, self.h = x, y, w, h
        self.sdc = u32.GetDC(0)
        self.mdc = g32.CreateCompatibleDC(self.sdc)
        self.bmp = g32.CreateCompatibleBitmap(self.sdc, w, h)
        g32.SelectObject(self.mdc, self.bmp)
        self.bi = BITMAPINFOHEADER()
        self.bi.biSize = ctypes.sizeof(self.bi)
        self.bi.biWidth, self.bi.biHeight = w, -h
        self.bi.biPlanes, self.bi.biBitCount = 1, 32
        self.buf = (ctypes.c_ubyte * (w * h * 4))()

    def grab(self):
        g32.BitBlt(self.mdc, 0, 0, self.w, self.h, self.sdc, self.x, self.y, 0x00CC0020 | 0x40000000)
        g32.GetDIBits(self.mdc, self.bmp, 0, self.h, self.buf, ctypes.byref(self.bi), 0)
        return np.frombuffer(self.buf, dtype=np.uint8).reshape(self.h, self.w, 4).copy()

    def grab_small(self, step=4):
        """Like grab() but returns a subsampled (H/step, W/step, 3) copy; much cheaper."""
        g32.BitBlt(self.mdc, 0, 0, self.w, self.h, self.sdc, self.x, self.y, 0x00CC0020 | 0x40000000)
        g32.GetDIBits(self.mdc, self.bmp, 0, self.h, self.buf, ctypes.byref(self.bi), 0)
        a = np.frombuffer(self.buf, dtype=np.uint8).reshape(self.h, self.w, 4)
        return a[::step, ::step, :3].copy()

    def close(self):
        g32.DeleteObject(self.bmp)
        g32.DeleteDC(self.mdc)
        u32.ReleaseDC(0, self.sdc)


def image_path(pid):
    h = k32.OpenProcess(PROCESS_QUERY_LIMITED, False, pid)
    if not h:
        return None
    try:
        buf = ctypes.create_unicode_buffer(1024)
        n = W.DWORD(1024)
        if k32.QueryFullProcessImageNameW(h, 0, buf, ctypes.byref(n)):
            return buf.value
        return None
    finally:
        k32.CloseHandle(h)


k32.QueryFullProcessImageNameW.argtypes = [W.HANDLE, W.DWORD, W.LPWSTR, ctypes.POINTER(W.DWORD)]


def is_uniform(img, tol=2):
    sub = img[::8, ::8, :3].astype(np.int16)
    return int(sub.max() - sub.min()) <= tol


def diff_frac(a, b, thr=12):
    """Fraction of pixels that differ by more than thr (frames must be the same shape)."""
    if a.shape != b.shape:
        return 1.0
    d = np.abs(a[:, :, :3].astype(np.int16) - b[:, :, :3].astype(np.int16)).max(axis=2)
    return float((d > thr).mean())


def save_png(img, path):
    from PIL import Image
    Image.fromarray(img[:, :, [2, 1, 0]]).save(path)


# ---- input -----------------------------------------------------------------
class MOUSEINPUT(ctypes.Structure):
    _fields_ = [("dx", W.LONG), ("dy", W.LONG), ("mouseData", W.DWORD), ("dwFlags", W.DWORD),
                ("time", W.DWORD), ("dwExtraInfo", ctypes.c_size_t)]


class KEYBDINPUT(ctypes.Structure):
    _fields_ = [("wVk", W.WORD), ("wScan", W.WORD), ("dwFlags", W.DWORD), ("time", W.DWORD),
                ("dwExtraInfo", ctypes.c_size_t)]


class _U(ctypes.Union):
    _fields_ = [("mi", MOUSEINPUT), ("ki", KEYBDINPUT)]


class INPUT(ctypes.Structure):
    _fields_ = [("type", W.DWORD), ("u", _U)]


u32.SendInput.argtypes = [W.UINT, ctypes.POINTER(INPUT), ctypes.c_int]


def move_to(x, y):
    u32.SetCursorPos(int(x), int(y))


def click(x, y):
    """Move and left-click at screen coords. Returns perf_counter at the button release."""
    u32.SetCursorPos(int(x), int(y))
    time.sleep(0.03)
    arr = (INPUT * 2)()
    arr[0].type = 0
    arr[0].u.mi.dwFlags = 0x0002
    arr[1].type = 0
    arr[1].u.mi.dwFlags = 0x0004
    u32.SendInput(1, ctypes.byref(arr[0]), ctypes.sizeof(INPUT))
    time.sleep(0.02)
    t = time.perf_counter()
    u32.SendInput(1, ctypes.byref(arr[1]), ctypes.sizeof(INPUT))
    return t  # time of the button release (a click fires on release)


def key(vk, ctrl=False, shift=False, alt=False):
    mods = [m for m, on in ((0x11, ctrl), (0x10, shift), (0x12, alt)) if on]
    seq = [(m, 0) for m in mods] + [(vk, 0), (vk, 2)] + [(m, 2) for m in reversed(mods)]
    arr = (INPUT * len(seq))()
    for i, (v, fl) in enumerate(seq):
        arr[i].type = 1
        arr[i].u.ki.wVk = v
        arr[i].u.ki.dwFlags = fl
    t = time.perf_counter()
    u32.SendInput(len(seq), arr, ctypes.sizeof(INPUT))
    return t


k32.Process32FirstW.argtypes = [W.HANDLE, ctypes.POINTER(PROCESSENTRY32W)]
k32.Process32NextW.argtypes = [W.HANDLE, ctypes.POINTER(PROCESSENTRY32W)]


def wheel(x, y, notches):
    """Mouse wheel at screen coords; positive notches scroll up."""
    u32.SetCursorPos(int(x), int(y))
    time.sleep(0.03)
    for _ in range(abs(notches)):
        arr = (INPUT * 1)()
        arr[0].type = 0
        arr[0].u.mi.mouseData = (120 if notches > 0 else -120) & 0xFFFFFFFF
        arr[0].u.mi.dwFlags = 0x0800
        u32.SendInput(1, arr, ctypes.sizeof(INPUT))
        time.sleep(0.01)
