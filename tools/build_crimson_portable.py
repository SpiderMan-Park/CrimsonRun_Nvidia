"""Embed the verified Crimson executor with its shared keyboard profile."""

from hashlib import sha256
import json
from pathlib import Path
import zlib
import struct
import sys


def verified(data, file):
    if len(data) != file["size"] or sha256(data).hexdigest() != file["sha256"]:
        raise ValueError(f'This is not the expected portable file: {file["name"]}')
    return data


def check_static_crt(exe):
    # Read the PE32+ import directory. Looking for strings in the whole image
    # would also match optional components and diagnostic messages.
    def u32(p): return struct.unpack_from("<I", exe, p)[0]
    def u16(p): return struct.unpack_from("<H", exe, p)[0]
    hdr = u32(0x3c)
    opt = hdr + 24
    if exe[hdr:hdr + 4] != b"PE\0\0" or u16(hdr + 4) != 0x8664 or u16(opt) != 0x20b:
        raise ValueError("Expected a Windows x64 executable")
    sections = opt + u16(hdr + 20)
    def offset(rva):
        for i in range(u16(hdr + 6)):
            section = sections + 40 * i
            rel = rva - u32(section + 12)
            if 0 <= rel < u32(section + 16):
                return u32(section + 20) + rel
        raise ValueError("Invalid PE section")
    imports = offset(u32(opt + 120))
    while u32(imports + 12):
        i = offset(u32(imports + 12))
        dll = exe[i:exe.index(b"\0", i)].lower()
        if dll.startswith((b"msvcp1", b"vcruntime", b"concrt1")):
            raise ValueError("Static VC++ runtime required. Rebuild with tools/build_fusion.ps1.")
        imports += 20


def verify_streamline(assets):
    payload = assets / "nvidia-streamline-2.14.16.bin"
    if not payload.is_file():
        return False
    files = json.loads((assets / "nvidia-streamline-2.14.16.json").read_bytes())
    if [f["name"] for f in files] != [
        "nvngx_dlss.dll", "nvngx_dlssg.dll", "sl.common.dll", "sl.dlss.dll", "sl.dlss_g.dll",
        "sl.interposer.dll", "sl.pcl.dll", "sl.reflex.dll",
    ]:
        raise ValueError("Unexpected files in the optional Streamline distribution")
    data = payload.read_bytes()
    for spec in files:
        n = struct.unpack_from("<I", data)[0]
        if len(data) < 4 + n:
            raise ValueError("Incomplete NVIDIA runtime")
        verified(zlib.decompress(data[4:4+n], -15), spec)
        data = data[4+n:]
    if data or not (assets / "nvidia-streamline-license.txt").stat().st_size:
        raise ValueError("Unexpected NVIDIA runtime data or missing notice")
    return True


def verify_microsoft(assets, required=False, launcher=None):
    webview = json.loads((assets / "webview2-x64.json").read_bytes())
    cabinet = assets / "webview2-x64.cab"
    vc = assets / "vc-runtime.bin"
    if required and not (cabinet.is_file() and vc.is_file()):
        raise SystemExit("Stage WebView2 and VC++ with tools/build_offline_runtime.py.")
    if cabinet.is_file():
        data = verified(cabinet.read_bytes(), webview["archive"])
        if launcher is not None:
            # Check the single cabinet in the PE resource without a second large search buffer.
            where = launcher.find(data[:256])
            if where < 0 or launcher.find(data[:256], where + 1) >= 0 or memoryview(launcher)[where:where + len(data)] != data:
                raise ValueError("Missing or duplicated WebView2 archive")
        del data
    if vc.is_file():
        files = json.loads((assets / "vc-runtime.json").read_bytes())
        if [f["name"] for f in files] != ["msvcp140.dll", "vcruntime140.dll", "vcruntime140_1.dll"]:
            raise ValueError("Unexpected Microsoft libraries")
        data = vc.read_bytes()
        if launcher is not None and launcher.count(data) != 1:
            raise ValueError("Missing or duplicated Microsoft VC runtime")
        for spec in files:
            n = struct.unpack_from("<I", data)[0]
            verified(zlib.decompress(data[4:4+n], -15), spec)
            data = data[4+n:]
        if data: raise ValueError("Unexpected VC runtime data")


def source_id(root):
    engine = root / "engine"
    apps = sorted(p.name for p in (engine / "apps").iterdir() if p.is_dir())
    if (root / "fusion").exists() or apps != ["victory"]:
        raise SystemExit("Expected one engine application under engine/apps.")
    digest = sha256()
    sources = [engine / name for name in ("Cargo.toml", "Cargo.lock", "UPSTREAM.json", "rust-toolchain.toml")]
    sources += [p for folder in ("apps", "crates") for p in (engine / folder).rglob("*")
                if p.is_file() and not {"target", "__pycache__"}.intersection(p.parts)]
    for path in sorted(sources, key=lambda p: p.as_posix()):
        digest.update(path.relative_to(engine).as_posix().encode("utf-8"))
        digest.update(b"\0")
        digest.update(sha256(path.read_bytes()).digest())
    return digest.hexdigest()


def main():
    root = Path(__file__).resolve().parents[1]
    source = root / "engine/target/diag/victory.exe"
    assets = Path(__file__).resolve().parents[1] / "src-tauri/assets/crimson-portable"
    manifest = json.loads((assets / "manifest.json").read_text(encoding="utf-8"))
    fingerprint = source_id(root)
    optional = verify_streamline(assets.parent)
    if sys.argv[1:] != ["--verify-release"]:
        verify_microsoft(assets.parent)
    if sys.argv[1:] == ["--verify-release"]:
        if not optional:
            raise SystemExit("The Windows client requires the verified NVIDIA libraries.")
        launcher = (root / "target/release/crimsonrun.exe").read_bytes()
        check_static_crt(launcher)
        verify_microsoft(assets.parent, required=True, launcher=launcher)
        if launcher.count((assets / "engine.deflate").read_bytes()) != 1:
            raise SystemExit("Expected one embedded engine")
        if optional and launcher.count((assets.parent / "nvidia-streamline-2.14.16.bin").read_bytes()) != 1:
            raise SystemExit("Missing or duplicated NVIDIA payload")
        if fingerprint.encode() not in launcher:
            raise SystemExit("Launcher manifest differs from engine sources")
        print("Verified launcher imports and payloads. Embedded NVIDIA runtime:", optional)
    if sys.argv[1:] in (["--verify"], ["--verify-release"]):
        if manifest.get("source_sha256") != fingerprint:
            raise SystemExit("Stale embedded engine. Run tools/build_fusion.ps1 first.")
        engine = zlib.decompress((assets / "engine.deflate").read_bytes(), wbits=-15)
        verified(engine, manifest["engine"])
        check_static_crt(engine)
        if not manifest["keyboard_profile"] or b"controller-bindings.ini" not in engine:
            raise SystemExit("Engine missing the shared keyboard profile.")
        print("Verified one embedded engine and its source fingerprint.")
        return
    if sys.argv[1:]:
        raise SystemExit("Use the local build or --verify only.")
    engine = source.read_bytes()
    check_static_crt(engine)
    manifest["source_sha256"] = fingerprint
    if not engine.startswith(b"MZ") or b"VICTORY_CRIMSON_CHILD" not in engine:
        raise SystemExit("Build the bundled Crimson engine first.")

    previous = manifest["engine"]
    manifest["engine"] = {
        "name": "Crimson.exe",
        "size": len(engine),
        "sha256": sha256(engine).hexdigest(),
    }
    known = manifest.setdefault("previous_engines", [])
    if previous["sha256"] != manifest["engine"]["sha256"] and not any(
        item["sha256"] == previous["sha256"] for item in known
    ):
        known.append({key: previous[key] for key in ("size", "sha256")})
    manifest["keyboard_profile"] = b"controller-bindings.ini" in engine
    compressor = zlib.compressobj(level=9, wbits=-15)
    payload = compressor.compress(engine) + compressor.flush()
    (assets / "engine.deflate").write_bytes(payload)
    (assets / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8", newline="\n")
    print(f"Embedded the executor in {len(payload):,} bytes.")


if __name__ == "__main__":
    main()
