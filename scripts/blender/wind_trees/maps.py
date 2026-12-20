"""Verify locally packed source textures. Use --fetch explicitly to get missing CC0 assets."""

from pathlib import Path
from urllib.request import urlopen
import argparse
import hashlib
import json
import shutil
import tempfile


def verify(path, entry):
    if path.stat().st_size != entry["bytes"]:
        raise ValueError(f"Unexpected file size for {path.name}")
    with path.open("rb") as stream:
        if hashlib.file_digest(stream, "sha256").hexdigest() != entry["sha256"]:
            raise ValueError(f"Unexpected file contents for {path.name}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--fetch", action="store_true")
    parser.add_argument("--field-light", action="store_true")
    args = parser.parse_args()
    root = Path(__file__).resolve().parent
    directory = root / "maps"
    files = json.loads((root / "maps.json").read_text(encoding="utf8"))
    if args.fetch:
        directory.mkdir(exist_ok=True)
    for name, entry in files.items():
        if name.startswith("lythwood_field_") and not args.field_light:
            continue
        url = entry["url"]
        if Path(name).name != name or not url.startswith("https://dl.polyhaven.org/file/ph-assets/"):
            raise ValueError(f"Invalid source for {name}")
        path = directory / name
        if not path.exists():
            if not args.fetch:
                raise FileNotFoundError(f"{name} is missing. Use --fetch to download the texture set.")
            with tempfile.TemporaryDirectory(dir=directory) as temporary:
                candidate = Path(temporary) / name
                with urlopen(url, timeout=90) as response, candidate.open("wb") as stream:
                    shutil.copyfileobj(response, stream)
                verify(candidate, entry)
                candidate.rename(path)
        verify(path, entry)
        print("OK", path.name)


if __name__ == "__main__":
    main()
