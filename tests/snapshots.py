"""Open the visual gallery, inspect Git changes, or retrieve snapshot PNGs."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import webbrowser

REPO = Path(__file__).resolve().parent.parent
ARTIFACT = REPO / "artifact"
SUITES = {"3d": "tests/transport_quality", "2d": "src/svg/tests"}


def workspace_pngs(suite):
    root = REPO / SUITES[suite]
    return {path.relative_to(root).as_posix(): path for path in sorted(root.rglob("*"))
            if path.suffix.lower() == ".png" and not path.is_symlink() and path.is_file()}


def git(*args):
    return subprocess.run(["git", "--no-optional-locks", *args], cwd=REPO,
                          capture_output=True, check=True).stdout


def revision_pngs(suite, at):
    # Git's NUL-delimited blob records keep paths intact (research credits D64).
    root = SUITES[suite]
    if at == "index":
        records = git("ls-files", "--stage", "-z", "--", root)
    else:
        records = git("ls-tree", "-r", "-z", "HEAD", "--", root)
    images = {}
    for record in records.decode("utf-8", errors="surrogateescape").split("\0"):
        if not record:
            continue
        metadata, filename = record.split("\t", 1)
        if not filename.startswith(root + "/") or not filename.lower().endswith(".png"):
            continue
        mode, first, second = metadata.split()
        if at == "index" and second != "0":
            raise ValueError(f"Unmerged snapshot path: {filename}")
        if mode in {"100644", "100755"}:
            images[filename.removeprefix(root + "/")] = first if at == "index" else second
    return images


def diff_rows(suite, current):
    head, index = revision_pngs(suite, "head"), revision_pngs(suite, "index")
    algorithm = git("rev-parse", "--show-object-format").decode("ascii").strip()
    for name in sorted(head.keys() | index.keys() | current.keys()):
        before, saved = head.get(name), index.get(name)
        active = None
        if name in current:
            data = current[name].read_bytes()
            # Use the repository's object format for raw PNG bytes, like hash-object --no-filters.
            digest = hashlib.new(algorithm, b"blob %d\0" % len(data))
            digest.update(data)
            active = digest.hexdigest()
        if before != saved or saved != active:
            yield {"path": name, "staged": before != saved, "unstaged": saved != active,
                   "head": before, "index": saved, "work": active}


def selected_changes(suite, current, scope, prefix):
    for row in diff_rows(suite, current):
        if prefix and not row["path"].startswith(prefix.rstrip("/") + "/"):
            continue
        if scope == "all" or row[scope]:
            yield row


def export_revision(images, folder):
    # One batch process retains the raw contents without per-image Git startup.
    with subprocess.Popen(["git", "cat-file", "--batch"], cwd=REPO,
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE) as blobs:
        for name, oid in images.items():
            blobs.stdin.write(oid.encode("ascii") + b"\n")
            blobs.stdin.flush()
            header = blobs.stdout.readline().split()
            if len(header) != 3 or header[1] != b"blob":
                raise ValueError(f"Missing PNG blob: {name}")
            size = int(header[2])
            data = blobs.stdout.read(size)
            if len(data) != size or blobs.stdout.read(1) != b"\n":
                raise ValueError(f"Truncated PNG blob: {name}")
            path = folder / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)
        blobs.stdin.close()
        if blobs.wait() != 0:
            raise RuntimeError("Git could not read snapshot PNGs")


def image_files(suite, at, names, prefix, changed, scope):
    current = workspace_pngs(suite)
    images = current if at == "work" else revision_pngs(suite, at)
    chosen = set(images)
    if names:
        missing = set(names) - chosen
        if missing:
            raise ValueError("PNG missing from " + at + ": " + ", ".join(sorted(missing)))
        chosen.intersection_update(names)
    if prefix:
        chosen = {name for name in chosen if name.startswith(prefix.rstrip("/") + "/")}
    if changed:
        chosen.intersection_update(row["path"] for row in selected_changes(suite, current, scope, prefix))
    if not chosen:
        return []
    names = sorted(chosen)
    if at == "work":
        return [str(current[name]) for name in names]
    ARTIFACT.mkdir(exist_ok=True)
    temporary = tempfile.mkdtemp(prefix=f"snapshots-{suite}-{at}-", dir=ARTIFACT)
    folder = Path(temporary)
    export_revision({name: images[name] for name in names}, folder)
    return [str(folder / name) for name in names]


def gallery():
    suites, changes = {}, {}
    for suite in SUITES:
        current = workspace_pngs(suite)
        suites[suite] = list(current)
        try:
            changes[suite] = {row["path"]: [row["staged"], row["unstaged"]]
                              for row in diff_rows(suite, current)}
        except (OSError, subprocess.CalledProcessError, ValueError) as err:
            print(f"Git comparison unavailable for {suite}: {err}", file=sys.stderr)
    ARTIFACT.mkdir(exist_ok=True)
    # A classic script also loads when index.html is opened as a local file (D63).
    with tempfile.NamedTemporaryFile(mode="w", encoding="utf-8", dir=ARTIFACT,
                                     delete=False) as stream:
        temporary = Path(stream.name)
        stream.write("window.snapshotView = ")
        json.dump({"suites": suites, "changes": changes, "time": int(time.time())}, stream)
        stream.write(";\n")
    try:
        temporary.replace(ARTIFACT / "snapshot-view.js")
    finally:
        temporary.unlink(missing_ok=True)
    return REPO / "tests/index.html"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    viewer = commands.add_parser("open", help="Refresh and open the local gallery")
    viewer.add_argument("--refresh-only", action="store_true")
    compare = commands.add_parser("diff", help="List changed PNGs")
    export = commands.add_parser("files", aliases=["extract"],
                                 help="List worktree PNG paths or retrieve a Git version")
    for sub in (compare, export):
        sub.add_argument("suite", choices=SUITES)
        sub.add_argument("--scope", choices=("all", "staged", "unstaged"), default="all")
        sub.add_argument("--prefix", help="Only paths inside this case or folder")
        sub.add_argument("--json", action="store_true")
    export.add_argument("--at", choices=("head", "index", "work"), default="work")
    export.add_argument("--file", action="append", help="Exact PNG path relative to the suite")
    export.add_argument("--changed", action="store_true", help="Only PNGs shown by diff")
    export.add_argument("--all", action="store_true", help="Select every PNG")
    args = parser.parse_args()
    try:
        if args.command == "diff":
            rows = list(selected_changes(args.suite, workspace_pngs(args.suite), args.scope, args.prefix))
            if args.json:
                print(json.dumps(rows))
            else:
                for row in rows:
                    state = "+".join(flag for flag in ("staged", "unstaged") if row[flag])
                    print(f"{state}\t{row['path']}")
        elif args.command == "open":
            page = gallery()
            print(page)
            if not args.refresh_only:
                webbrowser.open(page.as_uri())
        else:
            if not (args.file or args.prefix or args.changed or args.all):
                export.error("choose --file, --prefix, --changed or --all")
            files = image_files(args.suite, args.at, args.file, args.prefix, args.changed, args.scope)
            if args.json:
                print(json.dumps(files))
            elif files:
                print("\n".join(files))
    except (OSError, subprocess.CalledProcessError, ValueError, RuntimeError) as err:
        parser.exit(1, f"{err}\n")


if __name__ == "__main__":
    main()
