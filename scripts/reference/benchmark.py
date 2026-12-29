"""Shared launch and build helpers for the reference tracer."""
import os
from pathlib import Path
import shutil
import subprocess

ROOT = Path(__file__).resolve().parents[2]


def run(*cmd, **env):
    clean = {k: v for k, v in os.environ.items()
             if not k.startswith('TRACE_')}
    if len(cmd) > 2 and cmd[2] == 'live':
        # Some Windows runners give each invocation a new LOCALAPPDATA.
        # Keep verified shader artifacts across runs, honoring user overrides.
        target = Path(clean.get('CARGO_TARGET_DIR', ROOT/'target'))
        clean.setdefault('TILEINK_NATIVE_SHADER_CACHE_DIR', str(target/'reference-shaders'))
    subprocess.run(cmd, cwd=ROOT, check=True, env=clean | env)


def build_binaries(root):
    binaries = {}
    for backend, flags in [('dx12', []), ('vulkan', ['--no-default-features', '--features', 'vulkan'])]:
        run('cargo', 'build', '--release', *flags, '--example', 'reference_trace')
        src = Path(os.environ.get('CARGO_TARGET_DIR', ROOT/'target'))
        binaries[backend] = root / f'{backend}.exe'
        shutil.copy2(src / 'release/examples/reference_trace.exe', binaries[backend])
    return binaries
