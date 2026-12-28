# Ludifolio の窓（GPUI）を、ふだんの画面に出さずに起動し、押す・打つ・写す。Python と Pillow が要る（Windows だけ）。
#
#   python gui.py demo  <作業フォルダ> [件数]    作り物のデータ（作品名・表紙・番号はすべて架空）を作る。ふつうは 40 件
#   python gui.py start <作業フォルダ> [exe]     作り物のデータで起動し、窓が閉じるまで動き続ける（裏で動かす）。
#                                                exe を書かなければ server/target/debug/ludifolio-bin.exe
#   python gui.py do    <作業フォルダ> 操作 ...  書いた順に操作する（窓が出る前なら、出るまで待つ）
#   python gui.py stop  <作業フォルダ>           窓を閉じて、終わるまで待つ
#
# 操作（場所は、窓の中身の左上からのピクセル。写した画像の場所と同じ）：
#   c:x,y 押す ／ m:x,y 重ねる ／ w:x,y,n ホイール（n は回す数。下へは負の数） ／ t:文字 打つ ／ k:番号 キー（仮想キーコード。Enter は 13）
#   r:幅,高さ 窓の中身の大きさ ／ i 画面が止まるまで待つ（10 秒まで） ／ z:秒 決まった時間を待つ ／ s:名前 <作業フォルダ>/shots/名前.png に写す
#
# 見えない別のデスクトップで動かすので、使っている人の画面・マウス・キーボードには触らない。
# 入力は PostMessage でこの窓だけに送り、写すのは PrintWindow でこの窓だけ
import ctypes as C
import json
import os
import re
import sys
import time
from ctypes import wintypes as W

from PIL import Image, ImageChops, ImageDraw

DESKTOP = "ludifolio-gui-check"
PORT = 18890
REPO = os.path.abspath(os.path.join(os.path.dirname(__file__), "../../.."))
u = C.WinDLL("user32", use_last_error=True)
k = C.WinDLL("kernel32", use_last_error=True)
g = C.WinDLL("gdi32")


class STARTUPINFO(C.Structure):
    _fields_ = (
        [("cb", W.DWORD), ("reserved", W.LPWSTR), ("desktop", W.LPWSTR), ("title", W.LPWSTR)]
        + [(n, W.DWORD) for n in "x y w h cols rows fill flags".split()]
        + [("show", W.WORD), ("cb2", W.WORD), ("reserved2", C.c_void_p)]
        + [(n, W.HANDLE) for n in "stdin stdout stderr".split()]
    )


class PROCESS_INFORMATION(C.Structure):
    _fields_ = [("process", W.HANDLE), ("thread", W.HANDLE), ("pid", W.DWORD), ("tid", W.DWORD)]


class BITMAPINFOHEADER(C.Structure):
    _fields_ = [("size", W.DWORD), ("w", W.LONG), ("h", W.LONG), ("planes", W.WORD), ("bits", W.WORD)] + [
        (n, W.DWORD) for n in "compression image xppm yppm used important".split()
    ]


ENUM = C.WINFUNCTYPE(W.BOOL, W.HWND, W.LPARAM)
for dll, name, args, res in (
    (u, "CreateDesktopW", [W.LPCWSTR, C.c_void_p, C.c_void_p, W.DWORD, W.DWORD, C.c_void_p], W.HANDLE),
    (u, "SetThreadDesktop", [W.HANDLE], W.BOOL),
    (u, "SetProcessDpiAwarenessContext", [C.c_void_p], W.BOOL),
    (u, "EnumDesktopWindows", [W.HANDLE, ENUM, W.LPARAM], W.BOOL),
    (u, "GetWindowThreadProcessId", [W.HWND, C.POINTER(W.DWORD)], W.DWORD),
    (u, "GetClassNameW", [W.HWND, W.LPWSTR, C.c_int], C.c_int),
    (u, "IsWindowVisible", [W.HWND], W.BOOL),
    (u, "GetWindowRect", [W.HWND, C.POINTER(W.RECT)], W.BOOL),
    (u, "GetClientRect", [W.HWND, C.POINTER(W.RECT)], W.BOOL),
    (u, "ClientToScreen", [W.HWND, C.POINTER(W.POINT)], W.BOOL),
    (u, "SetWindowPos", [W.HWND, W.HWND, C.c_int, C.c_int, C.c_int, C.c_int, W.UINT], W.BOOL),
    (u, "PostMessageW", [W.HWND, W.UINT, W.WPARAM, W.LPARAM], W.BOOL),
    (u, "PrintWindow", [W.HWND, W.HDC, W.UINT], W.BOOL),
    (u, "GetDC", [W.HWND], W.HDC),
    (u, "ReleaseDC", [W.HWND, W.HDC], C.c_int),
    (g, "CreateCompatibleDC", [W.HDC], W.HDC),
    (g, "CreateCompatibleBitmap", [W.HDC, C.c_int, C.c_int], W.HBITMAP),
    (g, "SelectObject", [W.HDC, W.HANDLE], W.HANDLE),
    (g, "DeleteObject", [W.HANDLE], W.BOOL),
    (g, "DeleteDC", [W.HDC], W.BOOL),
    (g, "GetDIBits", [W.HDC, W.HBITMAP, W.UINT, W.UINT, C.c_void_p, C.c_void_p, W.UINT], C.c_int),
    (k, "CreateProcessW", [W.LPCWSTR, W.LPWSTR, C.c_void_p, C.c_void_p, W.BOOL, W.DWORD, C.c_void_p, W.LPCWSTR, C.c_void_p, C.c_void_p], W.BOOL),
    (k, "OpenProcess", [W.DWORD, W.BOOL, W.DWORD], W.HANDLE),
    (k, "WaitForSingleObject", [W.HANDLE, W.DWORD], W.DWORD),
    (k, "TerminateProcess", [W.HANDLE, W.UINT], W.BOOL),
):
    f = getattr(dll, name)
    f.argtypes, f.restype = args, res


def demo(work, count):
    """作り物のライブラリ。「作品を集める」を押さなくても、目録・表紙・設定がそろった形で始まる"""
    data, games = os.path.join(work, "data"), os.path.join(work, "games")
    if os.path.exists(data):
        sys.exit(f"もうあります: {data}")
    os.makedirs(os.path.join(data, "covers"))
    words = ["架空の森", "星降る駅", "夜更けの図書館", "ねこの錬金術", "砂の塔", "青い灯台", "まぼろしの庭", "遠い鐘"]
    items, covers = [], {}
    for i in range(count):
        code, title, version = f"RJ{1000000 + i:08d}", f"{words[i % len(words)]} {i}", f"1.{i % 40:02d}"
        name = f"[{code}] {title} v{version}"
        folder = os.path.join(games, name)
        os.makedirs(folder)  # 本当に作っておかないと、一覧から外れる
        open(os.path.join(folder, "Game.exe"), "wb").close()
        items.append(dict(Path=folder, Name=name, Code=code, Version=version, IsArchive=False, Size=(i + 1) * 12345678))
        im = Image.new("RGB", (560, 420), ((i * 37) % 200 + 40, (i * 71) % 200 + 40, (i * 113) % 200 + 40))
        ImageDraw.Draw(im).ellipse((160, 90, 400, 330), fill="white")
        im.save(os.path.join(data, "covers", f"{code}.jpg"), quality=85)
        covers[code] = dict(title=title, file=f"{code}.jpg", missing=False, at="2026-12-01T00:00:00")
    bookmarks = os.path.join(work, "Bookmarks")  # ないと、この PC のブラウザのブックマークが入る
    url = dict(type="url", name="架空の森 [RJ01000000]", url="https://www.dlsite.com/maniax/work/=/product_id/RJ01000000.html")
    bar = dict(type="folder", name="ブックマーク バー", children=[url])
    with open(os.path.join(REPO, "server/Cargo.toml"), encoding="utf-8") as t:
        version = re.search(r'^version = "([\d.]+)"', t.read(), re.M)[1]
    for path, value in (
        (bookmarks, dict(version=1, roots=dict(bookmark_bar=bar))),
        (os.path.join(data, "settings.json"), dict(Sources=[bookmarks], GameDirs=[games])),
        (os.path.join(data, "library.json"), dict(ScannedAt="2026-12-01T21:00:00", MissingDirs=[], UnreadableDirs=[], Items=items)),
        (os.path.join(data, "covers", "index.json"), covers),
        (os.path.join(data, "update-check.json"), dict(allow=False, lastRun=version)),  # 新しい版のお知らせの帯を出さない
    ):
        with open(path, "w", encoding="utf-8") as f:
            json.dump(value, f, ensure_ascii=False)
    print(f"{count} 件: {data}")


def use_desktop():
    h = u.CreateDesktopW(DESKTOP, None, None, 0, 0x10000000, None)  # もうあれば、それを開く
    if not h or not u.SetThreadDesktop(h):
        sys.exit(f"デスクトップを使えません（{C.get_last_error()}）")
    return h


def find(desktop, pid):
    out = []

    @ENUM
    def each(h, _):
        p, name = W.DWORD(), C.create_unicode_buffer(64)
        u.GetWindowThreadProcessId(h, C.byref(p))
        u.GetClassNameW(h, name, 64)
        if p.value == pid and name.value == "Zed::Window" and u.IsWindowVisible(h):
            out.append(h)
        return True

    u.EnumDesktopWindows(desktop, each, 0)
    return out[0] if out else None


def start(work, exe):
    if not os.path.exists(os.path.join(work, "data", "settings.json")):
        sys.exit("先に demo で作り物のデータを作ってください")
    exe = os.path.abspath(exe)
    if os.path.basename(exe).lower() != "ludifolio-bin.exe":
        sys.exit("exe の名前は ludifolio-bin.exe にしてください（ほかの名前だと、デスクトップにショートカットを置く）")
    desktop = use_desktop()
    if window(desktop, work):
        sys.exit("もう起動しています（stop で閉じる）")
    si, pi = STARTUPINFO(), PROCESS_INFORMATION()
    si.cb, si.desktop = C.sizeof(si), DESKTOP
    line = f'"{exe}" -DataDir "{os.path.join(work, "data")}" -Port {PORT} -FakeDLsite -FakeLaunch -NoRecycle -SkipBrowserCheck'
    if not k.CreateProcessW(exe, C.create_unicode_buffer(line), None, None, False, 0, None, work, C.byref(si), C.byref(pi)):
        sys.exit(f"起動できません（{C.get_last_error()}）")
    until = time.time() + 20
    while not find(desktop, pi.pid):
        if time.time() > until or k.WaitForSingleObject(pi.process, 0) == 0:
            k.TerminateProcess(pi.process, 1)
            sys.exit("窓が出ません（<作業フォルダ>/data/error.log を見る）")
        time.sleep(0.05)
    with open(os.path.join(work, "pid.txt"), "w") as f:
        f.write(str(pi.pid))
    print("起動しました", flush=True)
    k.WaitForSingleObject(pi.process, 0xFFFFFFFF)
    print("終わりました")


def window(desktop, work):
    try:
        with open(os.path.join(work, "pid.txt")) as f:
            return find(desktop, int(f.read()))
    except (OSError, ValueError):  # まだ起動していない・書いている途中
        return None


def shot(h):
    """窓の中身だけ（見えない縁と題の帯は切る）"""
    r, c, p = W.RECT(), W.RECT(), W.POINT(0, 0)
    u.GetWindowRect(h, C.byref(r))
    u.GetClientRect(h, C.byref(c))
    u.ClientToScreen(h, C.byref(p))
    w, hh = r.right - r.left, r.bottom - r.top
    dc = u.GetDC(None)
    mem = g.CreateCompatibleDC(dc)
    bmp = g.CreateCompatibleBitmap(dc, w, hh)
    old = g.SelectObject(mem, bmp)
    ok = u.PrintWindow(h, mem, 2)  # 2 = PW_RENDERFULLCONTENT
    g.SelectObject(mem, old)
    info, buf = BITMAPINFOHEADER(C.sizeof(BITMAPINFOHEADER), w, -hh, 1, 32), C.create_string_buffer(w * hh * 4)
    g.GetDIBits(mem, bmp, 0, hh, buf, C.byref(info), 0)
    g.DeleteObject(bmp)
    g.DeleteDC(mem)
    u.ReleaseDC(None, dc)
    if not ok:
        sys.exit("写せません")
    x, y = p.x - r.left, p.y - r.top
    return Image.frombuffer("RGB", (w, hh), buf.raw, "raw", "BGRX", 0, 1).crop((x, y, x + c.right, y + c.bottom))


def settle(h, limit=10):
    """0.45 秒のあいだ画面が変わらなくなるまで待つ。入力欄の縦棒の点滅（細い縦長の変わり）は数えない"""

    def moved(a, b):
        box = a.size != b.size or ImageChops.difference(a, b).getbbox()
        return box and (box is True or box[2] - box[0] > 4 or box[3] - box[1] > 40)

    until, last, same = time.time() + limit, shot(h), 0
    while same < 3 and time.time() < until:
        time.sleep(0.15)
        now = shot(h)
        same = 0 if moved(now, last) else same + 1
        last = now
    if same < 3:
        print(f"{limit} 秒たっても画面が動いています")


def point(x, y):
    return (int(y) & 0xFFFF) << 16 | (int(x) & 0xFFFF)


def do(h, work, ops):
    def post(message, w, lp):
        u.PostMessageW(h, message, w, lp)

    for op in ops:
        kind, _, v = op.partition(":")
        if kind == "c":
            at = point(*map(float, v.split(",")))
            for message, w in ((0x200, 0), (0x201, 1), (0x202, 0)):  # WM_MOUSEMOVE・LBUTTONDOWN・LBUTTONUP
                post(message, w, at)
                time.sleep(0.05)
        elif kind == "m":
            post(0x200, 0, point(*map(float, v.split(","))))
        elif kind == "w":
            x, y, n = map(float, v.split(","))
            p = W.POINT(int(x), int(y))
            u.ClientToScreen(h, C.byref(p))
            for _ in range(int(abs(n))):
                post(0x20A, ((120 if n > 0 else -120) & 0xFFFF) << 16, point(p.x, p.y))  # WM_MOUSEWHEEL
                time.sleep(0.03)
        elif kind == "t":
            for ch in v:
                post(0x102, ord(ch), 0)  # WM_CHAR
                time.sleep(0.01)
        elif kind == "k":
            post(0x100, int(v), 1)  # WM_KEYDOWN・WM_KEYUP
            post(0x101, int(v), 0xC0000001 - (1 << 32))
        elif kind == "r":
            w, hh = map(int, v.split(","))
            r, c = W.RECT(), W.RECT()
            u.GetWindowRect(h, C.byref(r))
            u.GetClientRect(h, C.byref(c))
            w, hh = w + r.right - r.left - c.right, hh + r.bottom - r.top - c.bottom  # 枠の分を足す
            u.SetWindowPos(h, None, 0, 0, w, hh, 0x16)  # 動かさない・重なりを変えない・前に出さない
        elif kind == "i":
            settle(h)
        elif kind == "z":
            time.sleep(float(v))
        elif kind == "s":
            path = os.path.join(work, "shots", f"{v}.png")
            os.makedirs(os.path.dirname(path), exist_ok=True)
            im = shot(h)
            im.save(path)
            print(path, im.size)
        else:
            sys.exit(f"知らない操作です: {op}")
        time.sleep(0.1)


def main():
    if len(sys.argv) < 3 or sys.argv[1] not in ("demo", "start", "do", "stop"):
        sys.exit("使い方: gui.py demo|start|do|stop <作業フォルダ> ...（くわしくは、このファイルの頭）")
    command, work, rest = sys.argv[1], os.path.abspath(sys.argv[2]), sys.argv[3:]
    if command == "demo":
        return demo(work, int(rest[0]) if rest else 40)
    if command == "start":
        return start(work, rest[0] if rest else os.path.join(REPO, "server/target/debug/ludifolio-bin.exe"))
    desktop = use_desktop()
    until = time.time() + 20
    while not (h := window(desktop, work)):
        if command == "stop" or time.time() > until:
            sys.exit("窓がありません（start を裏で動かしているか見る）")
        time.sleep(0.1)
    if command == "do":
        return do(h, work, rest)
    pid = W.DWORD()
    u.GetWindowThreadProcessId(h, C.byref(pid))
    process = k.OpenProcess(0x100000, False, pid)  # SYNCHRONIZE
    u.PostMessageW(h, 0x10, 0, 0)  # WM_CLOSE
    if process and k.WaitForSingleObject(process, 15000) != 0:
        sys.exit("15 秒たっても終わりません")
    print("終わりました")


u.SetProcessDpiAwarenessContext(C.c_void_p(-4))  # 画面の拡大率によらず、場所と写した画像のピクセルをそろえる
sys.stdout.reconfigure(encoding="utf-8")
main()
