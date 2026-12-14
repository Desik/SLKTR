"""Package the Sound Crate audition page for offline use with no local server."""
import base64
import hashlib
import json
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
ASSETS = ROOT / "assets"
KITS = ASSETS / "sample-kits"
PACK = ASSETS / "presets"


def encode(path):
    return base64.b64encode(path.read_bytes()).decode("ascii")


def main():
    page = (ASSETS / "yard-tapes.html").read_text(encoding="utf-8")
    for font in (ASSETS / "fonts").glob("*.ttf"):
        name = f"fonts/{font.name}"
        if name in page:
            page = page.replace(name, "data:font/ttf;base64," + encode(font))
    page = page.replace("slktr-icon.png", "data:image/png;base64," + encode(ASSETS / "slktr-icon.png"))
    data = {"credits": (PACK / "CREDITS.txt").read_text(encoding="utf-8")}
    dist = ROOT / "dist"
    dist.mkdir(exist_ok=True)
    paths = sorted((KITS / "manifests").glob("*.json"))
    if len(paths) != 6:
        raise ValueError(f"Expected six preset manifests in {KITS / 'manifests'}, found {len(paths)}.")
    hashes = set()
    with zipfile.ZipFile(dist / "Sound-Crate.zip", "w", zipfile.ZIP_DEFLATED) as archive:
        for path in paths:
            bank = json.loads(path.read_text(encoding="utf-8"))
            if [pad["slot"] for pad in bank["pads"]] != list(range(16)):
                raise ValueError(f"Missing or misordered pads in {path}")
            data[path.relative_to(ASSETS).as_posix()] = bank
            for pad in bank["pads"]:
                name = f"{pad['slot']+1:02d} - {pad['name'].title()}.flac"
                if pad["file"] != name or Path(bank["name"]).name != bank["name"]:
                    raise ValueError(f"Unexpected pad path in {path}: {pad['file']}")
                source = PACK / bank["name"] / name
                digest = hashlib.sha256(source.read_bytes()).hexdigest()
                if digest != pad["sha256"] or digest in hashes:
                    raise ValueError(f"Duplicate or outdated audio: {source}")
                hashes.add(digest)
                data[source.relative_to(ASSETS).as_posix()] = encode(source)
                archive.write(source, f"Presets/{bank['name']}/{name}")
        for file in ["PRESETS.md", "PADS.md", "CREDITS.txt"]:
            archive.write(PACK / file, file)
        archive.write(ROOT / "LICENSE", "LICENSE")
    data["sample-kits/demo.mp3"] = encode(KITS / "demo.mp3")
    page = page.replace("const embedded = null;", "const embedded = " + json.dumps(data) + ";")
    out = dist / "Sound-Crate.html"
    out.write_text(page, encoding="utf-8")
    print(out)


if __name__ == "__main__":
    main()
