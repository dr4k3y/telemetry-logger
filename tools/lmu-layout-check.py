r"""Check crates/tl-lmu/src/layout.rs against Le Mans Ultimate's own header.

The game's SharedMemoryInterface headers may not be redistributed, so they
are read from the local installation. The script pairs the fields of each
struct in the header with the fields of the Rust struct (same order),
compiles a C++ program (MSVC) and a Rust example that print every field
offset and struct size, and compares them.

    python tools/lmu-layout-check.py ["<LMU folder>\Support\SharedMemoryInterface"]

Needs Visual Studio Build Tools (vcvars64.bat) and cargo. Run after game
updates that change the interface.
"""
import glob
import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
LAYOUT = ROOT / "crates" / "tl-lmu" / "src" / "layout.rs"
DEFAULT_SDK = r"C:\Program Files (x86)\Steam\steamapps\common\Le Mans Ultimate\Support\SharedMemoryInterface"

# C++ struct -> Rust struct
PAIRS = {
    "TelemWheelV01": "Wheel",
    "TelemInfoV01": "Telemetry",
    "VehicleScoringInfoV01": "VehicleScoring",
    "ScoringInfoV01": "Scoring",
}


def cpp_fields(text, name):
    body = re.search(r"struct\s+" + name + r"\s*\{(.*?)\n\s*\};", text, re.S).group(1)
    fields = []
    for line in body.splitlines():
        line = line.split("//")[0].strip()
        if not line.endswith(";") or "(" in line:
            continue
        m = re.match(r"(?:[\w:]+\s+)+\**\s*(\w+)\s*(\[[^\]]*\])*\s*;", line)
        if m:
            fields.append(m.group(1))
    return fields


def rust_fields(text, name):
    body = re.search(r"pub struct " + name + r" \{(.*?)\n\}", text, re.S).group(1)
    return re.findall(r"^\s*pub (\w+):", body, re.M)


def run(cmd, **kw):
    r = subprocess.run(cmd, capture_output=True, text=True, errors="replace", **kw)
    if r.returncode != 0:
        sys.exit(f"failed: {cmd}\n{r.stdout}\n{r.stderr}")
    return r.stdout


def main():
    sdk = Path(sys.argv[1] if len(sys.argv) > 1 else DEFAULT_SDK)
    header = (sdk / "InternalsPlugin.hpp").read_text(errors="replace")
    rust = LAYOUT.read_text(encoding="utf-8")

    cpp_lines, rs_lines = [], []
    for c, r in PAIRS.items():
        cf, rf = cpp_fields(header, c), rust_fields(rust, r)
        if len(cf) != len(rf):
            sys.exit(f"{c}: {len(cf)} fields in the header, {len(rf)} in {r}:\n{cf}\n{rf}")
        cpp_lines.append(f'printf("{r} size %zu\\n", sizeof({c}));')
        rs_lines.append(f'println!("{r} size {{}}", size_of::<{r}>());')
        for a, b in zip(cf, rf):
            cpp_lines.append(f'printf("{r}.{b} %zu\\n", offsetof({c}, {a}));')
            rs_lines.append(f'println!("{r}.{b} {{}}", offset_of!({r}, {b}));')
    for name, expr in [("TELEMETRY_OFFSET", "offsetof(SharedMemoryObjectOut, telemetry)"),
                       ("SCORING_OFFSET", "offsetof(SharedMemoryObjectOut, scoring)"),
                       ("TELEM_ARRAY_OFFSET", "offsetof(SharedMemoryObjectOut, telemetry) + offsetof(SharedMemoryTelemetryData, telemInfo)"),
                       ("VEHICLE_SCORING_OFFSET", "offsetof(SharedMemoryObjectOut, scoring) + offsetof(SharedMemoryScoringData, vehScoringInfo)"),
                       ("GAME_VERSION_OFFSET", "offsetof(SharedMemoryGeneric, gameVersion)"),
                       ("OPTIONS_LOCATION_OFFSET", "offsetof(SharedMemoryGeneric, appInfo) + offsetof(ApplicationStateV01, mOptionsLocation)"),
                       ("LAYOUT_SIZE", "sizeof(SharedMemoryLayout)")]:
        cpp_lines.append(f'printf("{name} %zu\\n", (size_t)({expr}));')
        rs_lines.append(f'println!("{name} {{}}", tl_lmu::layout::{name});')

    with tempfile.TemporaryDirectory() as tmp:
        cpp = Path(tmp) / "check.cpp"
        cpp.write_text('#include <cstdio>\n#include <cstddef>\n#include "SharedMemoryInterface.hpp"\n'
                       "int main() {\n" + "\n".join(cpp_lines) + "\nreturn 0;\n}\n")
        vcvars = (glob.glob(r"C:\Program Files*\Microsoft Visual Studio\*\*\VC\Auxiliary\Build\vcvars64.bat") or [None])[0]
        if not vcvars:
            sys.exit("vcvars64.bat not found (install Visual Studio Build Tools)")
        run(f'call "{vcvars}" >nul && cl /nologo /std:c++17 /EHsc /I "{sdk}" check.cpp', shell=True, cwd=tmp)
        cpp_out = run([str(Path(tmp) / "check.exe")])

    example = ROOT / "crates" / "tl-lmu" / "examples" / "layout_offsets.rs"
    example.parent.mkdir(exist_ok=True)
    example.write_text("use core::mem::{offset_of, size_of};\nuse tl_lmu::layout::*;\n"
                       "fn main() {\n" + "\n".join(rs_lines) + "\n}\n", encoding="utf-8")
    try:
        rs_out = run(["cargo", "run", "-q", "-p", "tl-lmu", "--example", "layout_offsets"], cwd=ROOT)
    finally:
        example.unlink()
        if not any(example.parent.iterdir()):
            example.parent.rmdir()

    bad = [(a, b) for a, b in zip(cpp_out.splitlines(), rs_out.splitlines()) if a != b]
    for a, b in bad:
        print(f"MISMATCH  header: {a:50}  rust: {b}")
    print(f"{len(cpp_out.splitlines())} offsets compared, {len(bad)} mismatches")
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
