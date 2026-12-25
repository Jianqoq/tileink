"""Install verified DXC packages independently of Cargo and renderer startup."""
import argparse
import hashlib
import io
import os
from pathlib import Path
import subprocess
import tarfile
from urllib.request import urlopen
import zipfile


PACKAGES = {
    ("Linux", "X64"): (
        "linux_dxc_2025_02_20.x86_64.tar.gz",
        "e0580d90dbf6053a783ddd8d5153285f0606e5deaad17a7a6452f03acdf88c71",
        "bin/dxc",
    ),
    ("Windows", "X64"): (
        "dxc_2025_02_20.zip",
        "70b1913a1bfce4a3e1a5311d16246f4ecdf3a3e613abec8aa529e57668426f85",
        "bin/x64/dxc.exe",
    ),
}


SER_PACKAGES = {
    ("Windows", "X64"): (
        "dxc_2026_09_29.zip",
        "ad31b1fc8443175d204f77a611fdb3ef2ec42759bdc2f1167368de24a4a7e7f1",
        "bin/x64/dxc.exe",
    ),
}


def install(platform, architecture, workspace, *, ser=False):
    version, packages = ("v1.9.2609", SER_PACKAGES) if ser else ("v1.8.2502", PACKAGES)
    name, expected, compiler = packages[platform, architecture]
    url = f"https://github.com/microsoft/DirectXShaderCompiler/releases/download/{version}/{name}"
    with urlopen(url, timeout=60) as response:
        data = response.read()
    if hashlib.sha256(data).hexdigest() != expected:
        raise ValueError(f"DXC SHA-256 mismatch: {name}")
    root = workspace / "target/toolchains" / f"dxc-{version}"
    root.mkdir(parents=True, exist_ok=True)
    if platform == "Windows":
        with zipfile.ZipFile(io.BytesIO(data)) as archive:
            archive.extractall(root)
    else:
        with tarfile.open(fileobj=io.BytesIO(data)) as archive:
            archive.extractall(root, filter="data")
    return (root / compiler).resolve()


def main():
    host = os.environ["RUNNER_OS"], os.environ["RUNNER_ARCH"]
    workspace = Path(os.environ["GITHUB_WORKSPACE"])
    compiler = install(*host, workspace)
    subprocess.run([str(compiler), "--version"], check=True)
    if host in SER_PACKAGES:
        alternate = install(*host, workspace, ser=True)
        subprocess.run([str(alternate), "--version"], check=True)
    with Path(os.environ["GITHUB_ENV"]).open("a", encoding="utf-8") as environment:
        environment.write(f"TILEINK_NATIVE_DXC_PATH={compiler}\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ser", action="store_true",
                        help="Install only the Windows x64 SER compiler in this checkout")
    if parser.parse_args().ser:
        path = install("Windows", "X64", Path(__file__).resolve().parents[3], ser=True)
        subprocess.run([str(path), "--version"], check=True)
    else:
        main()
