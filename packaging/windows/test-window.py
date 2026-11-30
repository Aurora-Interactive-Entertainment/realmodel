"""在独立 Windows 桌面测试安装向导，进入安装前通过关闭按钮退出。"""
import ctypes as ct
from ctypes import wintypes as win
from pathlib import Path
import subprocess
import sys
import time
import uuid

user = ct.windll.user32
kernel = ct.windll.kernel32
enumerate_proc = ct.WINFUNCTYPE(win.BOOL, win.HWND, win.LPARAM)
WM_NCHITTEST, BM_CLICK, WS_CAPTION = 0x84, 0xF5, 0xC00000


class StartupInfo(ct.Structure):
    _fields_ = [('size', win.DWORD), ('reserved', win.LPWSTR), ('desktop', win.LPWSTR),
                ('title', win.LPWSTR), ('geometry_and_flags', win.DWORD * 8),
                ('show', win.WORD), ('reserved_size', win.WORD), ('reserved_data', win.LPVOID),
                ('standard_handles', win.HANDLE * 3)]


class ProcessInfo(ct.Structure):
    _fields_ = [('process', win.HANDLE), ('thread', win.HANDLE),
                ('pid', win.DWORD), ('tid', win.DWORD)]


def visible(enum_func, parent):
    handles = []
    def collect(hwnd, _):
        if user.IsWindowVisible(win.HWND(hwnd)):
            handles.append(hwnd)
        return True
    enum_func(win.HANDLE(parent), enumerate_proc(collect), 0)
    return handles


def name(hwnd, func):
    value = ct.create_unicode_buffer(256)
    func(win.HWND(hwnd), value, len(value))
    return value.value


def wait_for(check, description):
    until = time.monotonic() + 8
    while time.monotonic() < until:
        result = check()
        if result:
            return result
        time.sleep(0.025)
    raise AssertionError(description)


def button(form, caption):
    return wait_for(lambda: next((h for h in visible(user.EnumChildWindows, form)
                                  if name(h, user.GetWindowTextW) == caption), None), caption)


def click(hwnd):
    user.PostMessageW(win.HWND(hwnd), BM_CLICK, 0, 0)


def verify(setup):
    # 桌面不切换到前台，测试不会占用用户的鼠标或键盘。
    user.CreateDesktopW.restype = win.HANDLE
    desktop_name = 'RealModel-' + uuid.uuid4().hex
    desktop = user.CreateDesktopW(desktop_name, None, None, 0, 0x1FF, None)
    assert desktop and user.SetThreadDesktop(win.HANDLE(desktop))
    start, process = StartupInfo(), ProcessInfo()
    start.size, start.desktop = ct.sizeof(start), desktop_name
    command = ct.create_unicode_buffer(subprocess.list2cmdline([str(setup), '/NORESTART']))
    assert kernel.CreateProcessW(None, command, None, None, False, 0, None, None,
                                 ct.byref(start), ct.byref(process))
    handle = win.HANDLE(process.process)
    def form_by_class(cls):
        return wait_for(lambda: next((h for h in visible(user.EnumDesktopWindows, desktop)
                                      if name(h, user.GetClassNameW) == cls), None), cls)
    try:
        form = form_by_class('TWizardForm')
        assert not user.GetWindowLongW(win.HWND(form), -16) & WS_CAPTION
        click(button(form, '最小化'))
        wait_for(lambda: user.IsIconic(win.HWND(form)), '最小化失败')
        user.ShowWindowAsync(win.HWND(form), 9)
        wait_for(lambda: not user.IsIconic(win.HWND(form)), '还原失败')
        # 文字透传，窗体接收系统标题命中，按钮仍接收客户区点击。
        for hwnd, hit in [(button(form, 'Model'), -1), (form, 2), (button(form, '下一步'), 1)]:
            rect = win.RECT()
            user.GetWindowRect(win.HWND(hwnd), ct.byref(rect))
            point = ((rect.top + 4) & 65535) << 16 | ((rect.left + 4) & 65535)
            assert user.SendMessageW(win.HWND(hwnd), WM_NCHITTEST, 0, point) == hit
        click(button(form, '关闭'))
        dialog = form_by_class('#32770')
        click(user.GetDlgItem(win.HWND(dialog), 7))  # 否，保留向导
        wait_for(lambda: user.IsWindowEnabled(win.HWND(form)), '取消退出后未恢复窗口')
        click(button(form, '关闭'))
        dialog = form_by_class('#32770')
        click(user.GetDlgItem(win.HWND(dialog), 6))  # 是，退出安装
        assert kernel.WaitForSingleObject(handle, 8000) == 0
        code = win.DWORD()
        assert kernel.GetExitCodeProcess(handle, ct.byref(code)) and code.value == 2
    finally:
        if kernel.WaitForSingleObject(handle, 0) != 0:
            subprocess.run(['taskkill', '/PID', str(process.pid), '/T', '/F'], capture_output=True)
        kernel.CloseHandle(win.HANDLE(process.thread))
        kernel.CloseHandle(handle)


if __name__ == '__main__':
    verify(Path(sys.argv[1]).resolve(strict=True))
    print('无系统标题栏、拖动命中、最小化还原、关闭确认均通过。')
