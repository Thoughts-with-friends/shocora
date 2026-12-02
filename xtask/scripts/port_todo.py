"""Writes docs/todo.md: every HLE export Cemu registers, checked when shocora has it.

Usage (from the repo root):
    cargo test -p wiiu_cafe_os dump_exports -- --ignored --nocapture > exports.txt
    python xtask/scripts/port_todo.py <Cemu src dir> exports.txt docs/todo.md
"""
import os
import re
import sys
from collections import defaultdict

PATTERNS = [
    re.compile(r'cafeExportRegister(?:TF)?\(\s*"([^"]+)"\s*,\s*([A-Za-z_][\w:]*)'),
    re.compile(r'osLib_addFunction\(\s*"([^"]+)"\s*,\s*"([^"]+)"'),
    re.compile(r'cafeExportRegisterFunc\(\s*[^,]+,\s*"([^"]+)"\s*,\s*"([^"]+)"'),
]
# Cemu registers the audio libraries under both names; shocora maps them the same way.
ALIASES = {"snd_core": "sndcore2", "snd_user": "snduser2"}
# Hand-written section of the output file, kept as is from this heading to the end.
LOG_HEADING = "## Implementation log"

# Exports left out on purpose, by library: the reason, and the names (None: every export of
# the library). Nintendo Network shut down in April 2024, so the games only need to find no
# network. Shown as `[-]` and counted apart; a registered one is a stub that fails.
WONT_PORT = {
    "nlibcurl": ("Nintendo Network is offline; no HTTP client is needed", None),
    "nsysnet": (
        "Nintendo Network is offline; games only need the socket calls to fail",
        {
            "socket", "mw_socket", "shutdown", "socketclose", "setsockopt", "getsockopt",
            "bind", "listen", "accept", "connect", "send", "recv", "sendto", "recvfrom",
            "recvfrom_ex", "sendto_multi", "sendto_multi_ex", "select", "getaddrinfo",
            "gethostbyname", "gethostbyaddr", "getpeername", "getsockname",
        },
    ),
}


def wont_port(lib, name):
    """The reason `name` is left out, or None when it is to be ported."""
    entry = WONT_PORT.get(lib)
    if entry is None or (entry[1] is not None and name not in entry[1]):
        return None
    return entry[0]

# Cemu subsystems outside the export tables, by source directory under src/Cafe.
SUBSYSTEMS = [
    ("IOSU/fsa", "FSA (file system IPC)"),
    ("IOSU/kernel", "IOSU kernel (IPC dispatch)"),
    ("IOSU/legacy/iosu_acp.cpp", "ACP (save data / title info)"),
    ("IOSU/legacy/iosu_act.cpp", "ACT (accounts)"),
    ("IOSU/legacy/iosu_crypto.cpp", "Crypto"),
    ("IOSU/legacy/iosu_fpd.cpp", "FPD (friends)"),
    ("IOSU/legacy/iosu_mcp.cpp", "MCP (title management)"),
    ("IOSU/legacy/iosu_nim.cpp", "NIM (updates)"),
    ("IOSU/nn/boss", "BOSS (SpotPass)"),
    ("IOSU/ODM", "ODM (disc drive)"),
    ("IOSU/PDM", "PDM (play stats)"),
    ("IOSU/ccr_nfc", "CCR NFC (amiibo)"),
    ("OS/RPL", "RPL loader"),
    ("HW/Espresso", "CPU (Espresso)"),
    ("HW/Latte", "GPU (Latte)"),
    ("HW/MMU", "MMU"),
    ("HW/SI", "SI"),
    ("HW/VI", "VI"),
    ("HW/AI", "AI (audio output)"),
    ("Filesystem", "File systems (WUD/WUX/WUA/extracted)"),
    ("Account", "Account management"),
    ("GameProfile", "Game profiles"),
    ("GraphicPack", "Graphic packs"),
    ("TitleList", "Title list"),
    ("GamePatch.cpp", "Per-game patches"),
]


def cemu_exports(src):
    found = set()
    libs = os.path.join(src, "Cafe", "OS", "libs")
    for root, _, files in os.walk(libs):
        for f in files:
            if not f.endswith(".cpp"):
                continue
            with open(os.path.join(root, f), encoding="utf-8", errors="ignore") as fh:
                text = fh.read()
            rel = os.path.relpath(os.path.join(root, f), libs).replace("\\", "/")
            for pattern in PATTERNS:
                for m in pattern.finditer(text):
                    lib = ALIASES.get(m.group(1), m.group(1))
                    found.add((lib, m.group(2).split("::")[-1], rel))
    return found


def shocora_exports(path):
    have = set()
    with open(path, encoding="utf-8", errors="ignore") as fh:
        for line in fh:
            parts = line.split()
            if len(parts) == 3 and parts[0] == "EXPORT":
                have.add((ALIASES.get(parts[1], parts[1]).lower(), parts[2]))
    return have


def kept_log(path):
    """The hand-written log at the end of the previous output, or an empty one."""
    try:
        with open(path, encoding="utf-8") as fh:
            text = fh.read()
    except FileNotFoundError:
        text = ""
    at = text.find(LOG_HEADING)
    if at < 0:
        return [LOG_HEADING, "", "Ported features and fixes, newest first.", ""]
    return text[at:].rstrip("\n").split("\n") + [""]


def main():
    src, exports, out = sys.argv[1:4]
    cemu = cemu_exports(src)
    # The registry keys libraries in lower case (`TCL` is `tcl`).
    have = {(lib.lower(), name) for lib, name in shocora_exports(exports)}
    by_lib = defaultdict(dict)
    for lib, name, rel in cemu:
        by_lib[lib].setdefault(name, rel)
    total = sum(len(v) for v in by_lib.values())
    done = sum(
        1
        for lib, v in by_lib.items()
        for n in v
        if (lib.lower(), n) in have and not wont_port(lib, n)
    )
    skipped = sum(1 for lib, v in by_lib.items() for n in v if wont_port(lib, n))
    lines = [
        "# Cemu port TODO",
        "",
        "Work list for porting Cemu (`src/Cafe`) to shocora (`core/`).",
        "",
        "- The HLE export tables are generated by `xtask/scripts/port_todo.py`. A checked entry is",
        "  registered in shocora's HLE registry. The script header shows how to regenerate.",
        "- A registered function can still be simpler than Cemu's; parity is checked one by one.",
        "- `[-]` with a struck-out name marks an export left out on purpose (won't port); the",
        "  reason is given after it. These are not counted as remaining work; \"error stub\"",
        "  means shocora registers it only to report failure.",
        f"- The \"{LOG_HEADING[3:]}\" section is written by hand and kept across regenerations.",
        "",
        f"## Progress: HLE exports {done} / {total} (won't port: {skipped})",
        "",
        "| Library | Done | Won't port | Total |",
        "| --- | --- | --- | --- |",
    ]
    for lib in sorted(by_lib, key=str.lower):
        names = by_lib[lib]
        n = sum(1 for x in names if (lib.lower(), x) in have and not wont_port(lib, x))
        w = sum(1 for x in names if wont_port(lib, x))
        lines.append(f"| [{lib}](#lib-{lib.lower()}) | {n} | {w} | {len(names)} |")
    lines += ["", "## Cemu subsystems", ""]
    lines.append("Cemu code outside the export tables, ported to fit shocora's design.")
    lines.append("")
    for path, label in SUBSYSTEMS:
        lines.append(f"- [ ] {label} (`src/Cafe/{path}`)")
    lines += ["", "## HLE export", ""]
    for lib in sorted(by_lib, key=str.lower):
        names = by_lib[lib]
        lines.append(f'### <a id="lib-{lib.lower()}"></a>{lib}')
        lines.append("")
        if lib in WONT_PORT:
            lines.append(f"Won't port: {WONT_PORT[lib][0]}.")
            lines.append("")
        for name in sorted(names, key=lambda x: (names[x], x)):
            registered = (lib.lower(), name) in have
            if wont_port(lib, name):
                stub = ", error stub" if registered else ""
                lines.append(f"- [-] ~~`{name}`~~ ({names[name]}) — won't port{stub}")
            elif registered:
                lines.append(f"- [x] `{name}` ({names[name]})")
            else:
                lines.append(f"- [ ] `{name}` ({names[name]})")
        lines.append("")
    lines += kept_log(out)
    with open(out, "w", encoding="utf-8", newline="\n") as fh:
        fh.write("\n".join(lines))
    print(f"{done}/{total}")


if __name__ == "__main__":
    main()
