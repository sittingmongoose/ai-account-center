import plistlib
import struct
import sys

WINDOW = (600, 380)
ICON_SIZE = 128.0
APP = (160, 150)
SHORTCUT = (440, 150)
TREE, TABLE, LEAF = (32, 5), (2048, 11), (4096, 12)
BLOCKS = [TABLE, TREE, LEAF]
FREE = {power: [1 << power] for power in [*range(6, 11), *range(13, 31)]}


def record(name, key, form, value):
    text = name.encode("utf-16-be")
    return struct.pack(">I", len(text) // 2) + text + key + form + value


def blob(name, key, value):
    return record(name, key, b"blob", struct.pack(">I", len(value)) + value)


def settings(key, values):
    return blob(".", key, plistlib.dumps(values, fmt=plistlib.FMT_BINARY))


def icon(name, place):
    return blob(name, b"Iloc", struct.pack(">IIII", *place, 0xFFFFFFFF, 0xFFFF0000))


def window(app):
    bars = ["ContainerShowSidebar", "ShowPathbar", "ShowSidebar", "ShowStatusBar", "ShowTabView", "ShowToolbar"]
    view = {
        "arrangeBy": "none", "backgroundType": 0, "backgroundColorRed": 1.0, "backgroundColorGreen": 1.0,
        "backgroundColorBlue": 1.0, "gridOffsetX": 0.0, "gridOffsetY": 0.0, "gridSpacing": 100.0,
        "iconSize": ICON_SIZE, "labelOnBottom": True, "scrollPositionX": 0.0, "scrollPositionY": 0.0,
        "showIconPreview": True, "showItemInfo": False, "textSize": 13.0, "viewOptionsVersion": 1,
    }
    places = {app: APP, "Applications": SHORTCUT}
    return [
        settings(b"bwsp", {"WindowBounds": "{{240, 180}, {%d, %d}}" % WINDOW, **dict.fromkeys(bars, False)}),
        record(".", b"icvl", b"type", b"icnv"),
        settings(b"icvp", view),
        record(".", b"vSrn", b"long", struct.pack(">I", 1)),
        *(icon(name, places[name]) for name in sorted(places, key=str.lower)),
    ]


def store(records):
    free = [FREE.get(power, []) for power in range(32)]
    header = struct.pack(">4sIII16x", b"Bud1", TABLE[0], 1 << TABLE[1], TABLE[0])
    table = struct.pack(">II", len(BLOCKS), 0)
    table += struct.pack(">256I", *(offset | power for offset, power in BLOCKS), *[0] * (256 - len(BLOCKS)))
    table += struct.pack(">IB4sI", 1, 4, b"DSDB", BLOCKS.index(TREE))
    table += b"".join(struct.pack(">I%dI" % len(offsets), len(offsets), *offsets) for offsets in free)
    tree = struct.pack(">IIIII", BLOCKS.index(LEAF), 0, len(records), 1, 4096)
    leaf = struct.pack(">II", 0, len(records)) + b"".join(records)
    file = bytearray(LEAF[0] + (1 << LEAF[1]))
    for (offset, power), part in [((0, 5), header), (TREE, tree), (TABLE, table), (LEAF, leaf)]:
        if len(part) > 1 << power:
            raise ValueError("The window layout does not fit.")
        file[offset:offset + len(part)] = part
    return struct.pack(">I", 1) + file


if __name__ == "__main__":
    with open(sys.argv[1], "wb") as file:
        file.write(store(window(sys.argv[2])))
