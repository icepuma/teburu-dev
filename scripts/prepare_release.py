"""Prepare and open a release PR from a clean main checkout."""

from datetime import date
import re
import subprocess
import sys

from release_artifacts import ROOT, check, fail, load_versions


def validate_version(root, version):
    old, npm = load_versions(root)
    if old != npm or not re.fullmatch(r"(?:0|[1-9][0-9]*)(?:\.(?:0|[1-9][0-9]*)){2}", version):
        fail("expected aligned manifests and a version X.Y.Z")
    if tuple(map(int, version.split("."))) < tuple(map(int, old.split("."))):
        fail("release version cannot decrease")
    return old


def update_versions(root, version):
    old = validate_version(root, version)
    cargo = root / "Cargo.toml"
    lines = cargo.read_text().splitlines(keepends=True)
    for index, line in enumerate(lines):
        if line.startswith(("version = ", "teburu = ", "teburu-")):
            lines[index] = line.replace(f'version = "{old}"', f'version = "{version}"')
    cargo.write_text("".join(lines))
    package = root / "packages/teburu-wasm/package.json"
    package.write_text(package.read_text().replace(f'"version": "{old}"', f'"version": "{version}"', 1))
    changelog = root / "CHANGELOG.md"
    text = changelog.read_text()
    heading = "## [Unreleased]"
    if text.count(heading) != 1:
        fail("expected one Unreleased section")
    if f"\n## [{version}]" not in text:
        text = text.replace(heading, f"{heading}\n\n## [{version}] - {date.today()}")
    else:
        # The first release already has a section. Fold subsequent changes into it.
        prefix, section = text.split(heading, 1)
        changes, existing = section.split(f"\n## [{version}]", 1)
        _, _, body = existing.partition("\n")
        text = f"{prefix}{heading}\n\n## [{version}] - {date.today()}\n{changes.rstrip()}\n{body}"
    changelog.write_text(text)


def prepare(version):
    def run(*cmd):
        subprocess.run(cmd, cwd=ROOT, check=True)

    def git(*args):
        return subprocess.check_output(["git", *args], cwd=ROOT, text=True).strip()

    if git("branch", "--show-current") != "main" or git("status", "--porcelain"):
        fail("start with a clean main checkout")
    validate_version(ROOT, version)
    tag = f"v{version}"
    branch = f"release/{tag}"
    run("git", "fetch", "origin", "main", "--tags")
    if git("rev-parse", "HEAD") != git("rev-parse", "FETCH_HEAD") or git("tag", "--list", tag):
        fail("update main and select an unused version")
    run("git", "switch", "-c", branch)
    update_versions(ROOT, version)
    for manifest in ("Cargo.toml", "fuzz/Cargo.toml"):
        run("cargo", "tree", "--manifest-path", manifest, "--depth", "0")
    check(ROOT, tag)
    title = f"chore(release): {version}"
    run("git", "add", "Cargo.toml", "Cargo.lock", "fuzz/Cargo.lock",
        "packages/teburu-wasm/package.json", "CHANGELOG.md")
    run("git", "commit", "-s", "-m", title)
    run("git", "push", "--set-upstream", "origin", branch)
    run("gh", "pr", "create", "--draft", "--base", "main", "--head", branch,
        "--title", title, "--body", f"Review CHANGELOG.md and the CI archives for {tag}. "
        "Merging publishes these files. Desktop Excel/VBA acceptance remains unexecuted.")


if __name__ == "__main__":
    prepare(sys.argv[1])
