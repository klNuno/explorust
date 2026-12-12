"""Render the notes for a stable release from its first-parent history."""
import re
import subprocess
import sys
import tomllib
from pathlib import Path


def git(*args):
    return subprocess.check_output(["git", *args], encoding="utf-8").strip()


def notes(tag):
    version = tomllib.loads(Path("Cargo.toml").read_text())["workspace"]["package"]["version"]
    if tag != f"v{version}" or not re.fullmatch(r"v[0-9]+\.[0-9]+\.[0-9]+", tag):
        raise SystemExit("Tag and workspace version must match")
    previous = next((t for t in git("tag", "--merged", "HEAD^", "--sort=-version:refname").splitlines()
                     if re.fullmatch(r"v[0-9]+\.[0-9]+\.[0-9]+", t)), None)
    commits = git("log", "--first-parent", "--format=%s", f"{previous}..HEAD" if previous else "HEAD")
    groups = {"feat": "Features", "fix": "Fixes", "perf": "Performance", "ci": "Build and release"}
    url = f"https://github.com/klNuno/explorust/releases/download/{tag}/explorust-setup.exe"
    lines = [
        "## Downloads", "", "| Platform | Download |", "| --- | --- |",
        f"| Windows 11 (x64) | [Installer (.exe)]({url}) |", "",
        "- Download and run the installer as an administrator. Save your work first.",
        "- The installer adds the self-signed explorust certificate to the machine's trusted roots and publishers.",
        "- Press Ctrl+Alt+Shift+F12 to return to Windows Explorer for this session.",
        "- Open **Check for explorust updates** in Start to check for a newer release.", "",
        "## What's changed",
    ]
    for kind, title in groups.items():
        changes = [s for s in commits.splitlines() if re.match(rf"^{kind}(?:\([^)]+\))?!?: ", s)]
        if changes:
            lines.extend(["", f"### {title}", "", *[f"- {s}" for s in changes]])
    return "\n".join(lines)


if __name__ == "__main__":
    print(notes(sys.argv[1]))
