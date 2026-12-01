"""Read the top-level Chrome document URL in one pid/window using macOS AX."""

import ctypes as c
import sys

ax = c.CDLL("/System/Library/Frameworks/ApplicationServices.framework/ApplicationServices")
cf = c.CDLL("/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation")
ptr = c.c_void_p
index = c.c_long
utf8 = 0x08000100


def bind(library, name, result, *arguments):
    function = getattr(library, name)
    function.restype = result
    function.argtypes = arguments
    return function


make_app = bind(ax, "AXUIElementCreateApplication", ptr, c.c_int)
copy_attribute = bind(ax, "AXUIElementCopyAttributeValue", c.c_int, ptr, ptr, c.POINTER(ptr))
# This is the same CGWindowID bridge used by agent-desktop for its w- identifiers.
window_number = bind(ax, "_AXUIElementGetWindow", c.c_int, ptr, c.POINTER(c.c_uint32))
make_string = bind(cf, "CFStringCreateWithCString", ptr, ptr, c.c_char_p, c.c_uint32)
read_string = bind(cf, "CFStringGetCString", c.c_bool, ptr, c.c_char_p, index, c.c_uint32)
release = bind(cf, "CFRelease", None, ptr)
count = bind(cf, "CFArrayGetCount", index, ptr)
item = bind(cf, "CFArrayGetValueAtIndex", ptr, ptr, index)
type_id = bind(cf, "CFGetTypeID", c.c_ulong, ptr)
url_type = bind(cf, "CFURLGetTypeID", c.c_ulong)
url_string = bind(cf, "CFURLGetString", ptr, ptr)


def attribute(element, name):
    key = make_string(None, name.encode(), utf8)
    if not key:
        return None
    value = ptr()
    try:
        if copy_attribute(element, key, c.byref(value)) == 0:
            return value.value
        return None
    finally:
        release(key)


def text(value):
    buffer = c.create_string_buffer(8193)
    if value and read_string(value, buffer, len(buffer), utf8):
        return buffer.value.decode("utf-8")
    return ""


def document_url(window):
    # Follow native containers to the first level of web documents. Stop at each
    # document root so iframe and page-authored controls cannot supply the URL.
    remaining = 256
    documents = []

    def visit(element, depth):
        nonlocal remaining
        remaining -= 1
        if remaining < 0 or depth > 16:
            raise ValueError("incomplete document search")
        role = attribute(element, "AXRole")
        if not role:
            raise ValueError("unreadable element")
        try:
            web_area = text(role) == "AXWebArea"
        finally:
            release(role)
        if web_area:
            url = attribute(element, "AXURL")
            try:
                if not url or type_id(url) != url_type():
                    raise ValueError("unreadable document URL")
                documents.append(text(url_string(url)))
            finally:
                if url:
                    release(url)
            return
        children = attribute(element, "AXChildren")
        if children:
            try:
                for i in range(count(children)):
                    visit(item(children, i), depth + 1)
            finally:
                release(children)

    visit(window, 0)
    return documents[0] if len(documents) == 1 else ""


def read_window(pid, wanted):
    app = make_app(pid)
    if not app:
        return ""
    try:
        windows = attribute(app, "AXWindows")
        if not windows:
            return ""
        try:
            candidates = []
            for i in range(count(windows)):
                window = item(windows, i)
                number = c.c_uint32()
                if window_number(window, c.byref(number)) == 0 and number.value == wanted:
                    candidates.append(window)
            return document_url(candidates[0]) if len(candidates) == 1 else ""
        finally:
            release(windows)
    finally:
        release(app)


try:
    observed = read_window(int(sys.argv[1]), int(sys.argv[2]))
    if observed and "\n" not in observed and "\r" not in observed:
        print(observed)
except (UnicodeError, ValueError):
    sys.exit(1)
