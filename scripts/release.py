"""Bind a complete release to one PR, CI run, Git tree and version."""

import hashlib
import io
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import zipfile

from release_artifacts import ROOT, check, fail, load_versions, sha256_file
from release_crates import CRATES
from release_cli import TARGETS, archive_name


def release_tag(pr, repo):
    head = pr["head"]
    if (pr["base"]["ref"] != "main" or head["repo"]["full_name"] != repo
            or not head["ref"].startswith("release/")):
        fail("expected a same-repository release PR into main")
    tag = head["ref"].removeprefix("release/")
    if not re.fullmatch(r"v[0-9]+\.[0-9]+\.[0-9]+", tag):
        fail("use release/vX.Y.Z")
    return tag


def assets(version):
    return {
        *(f"{name}-{version}.crate" for name in CRATES),
        *(archive_name(version, target) for target in TARGETS),
        f"teburu-{version}-source.tar.gz", f"teburu-wasm-{version}.tgz",
        "LICENSE", "LICENSE.npm", "SOURCE-OFFER.md", "sbom.cdx.json",
    }


def verify(directory, version):
    names = assets(version)
    if {p.name for p in directory.iterdir()} != names | {"SHA256SUMS"}:
        fail("missing or unexpected release assets")
    sums = []
    for name in sorted(names):
        path = directory / name
        if not path.is_file() or path.is_symlink() or not path.stat().st_size:
            fail(f"invalid asset {name}")
        sums.append(f"{sha256_file(path)}  {name}\n")
    if (directory / "SHA256SUMS").read_bytes() != "".join(sums).encode():
        fail("release checksums differ")


def api(path):
    return json.loads(subprocess.check_output(["gh", "api", path]))


def select_run(runs, repo, head):
    # Use only the latest matching run. Never fall back to a previous success.
    for run in runs:
        if (run["event"] == "pull_request" and run["path"] == ".github/workflows/ci.yml"
                and run["head_sha"] == head["sha"] and run["head_branch"] == head["ref"]
                and run["head_repository"]["full_name"] == repo):
            if run["conclusion"] != "success":
                fail("latest release CI did not pass")
            return run["id"]
    fail("no release CI for this PR head")


def unpack(data, digest, directory, version):
    if digest != "sha256:" + hashlib.sha256(data).hexdigest():
        fail("artifact digest mismatch")
    with zipfile.ZipFile(io.BytesIO(data)) as archive:
        # Never execute PR files or accept paths outside the fixed asset list.
        if sorted(archive.namelist()) != sorted(assets(version) | {"SHA256SUMS"}):
            fail("unexpected artifact contents")
        directory.mkdir()
        archive.extractall(directory)
    verify(directory, version)


def restore(repo, pr, name, directory, version):
    base = f"repos/{repo}/actions"
    head = pr["head"]
    runs = api(f"{base}/workflows/ci.yml/runs?event=pull_request&head_sha={head['sha']}")
    run = select_run(runs["workflow_runs"], repo, head)
    results = api(f"{base}/runs/{run}/artifacts?name={name}")
    if results["total_count"] != 1:
        fail("missing or ambiguous release artifact for this PR and merged tree")
    item = results["artifacts"][0]
    if item["name"] != name or item["expired"] or item["workflow_run"]["id"] != run:
        fail("expired or unrelated release artifact")
    data = subprocess.check_output(["gh", "api", f"{base}/artifacts/{item['id']}/zip"])
    unpack(data, item["digest"], directory, version)
    print(f"Verified {name} from CI run {run}, artifact {item['id']}, {item['digest']}")


def restore_crates(repo, number, directory):
    # The protected environment must run on main. Bind the archives to the
    # original merged tree even when main contains newer workflow fixes.
    if not re.fullmatch(r"[1-9][0-9]*", number):
        fail("expected a release PR number")
    base = f"repos/{repo}"
    pr = api(f"{base}/pulls/{number}")
    tag = release_tag(pr, repo)
    check(ROOT, tag)
    commit = pr["merge_commit_sha"]
    if not pr["merged"] or api(f"{base}/git/ref/tags/{tag}")["object"]["sha"] != commit:
        fail("release tag must point to the merged PR")
    merged = api(f"{base}/commits/{commit}")["commit"]
    if not merged["verification"]["verified"]:
        fail("release requires a verified merge commit")
    release = api(f"{base}/releases/tags/{tag}")
    if release["draft"] or release["tag_name"] != tag:
        fail("expected a published GitHub release")
    name = f"release-{number}-{pr['head']['sha']}-{merged['tree']['sha']}"
    restore(repo, pr, name, directory, tag[1:])
    digests = {item["name"]: item["digest"] for item in release["assets"]}
    for crate in CRATES:
        path = directory / f"{crate}-{tag[1:]}.crate"
        if digests.get(path.name) != "sha256:" + sha256_file(path):
            fail(f"{path.name} differs from the published GitHub release")
    return tag


def main(mode):
    event = json.loads(Path(os.environ["GITHUB_EVENT_PATH"]).read_text())
    repo = os.environ["GITHUB_REPOSITORY"]
    if mode == "restore-crates":
        if os.environ["GITHUB_EVENT_NAME"] != "workflow_dispatch" or os.environ["GITHUB_REF"] != "refs/heads/main":
            fail("crate publication requires a dispatch on main")
        tag = restore_crates(repo, event["inputs"]["pr"], ROOT / "dist")
        with open(os.environ["GITHUB_OUTPUT"], "a") as output:
            print(f"tag={tag}", file=output)
        return
    pr = event["pull_request"]
    tag = release_tag(pr, repo)
    check(ROOT, tag)
    version, _ = load_versions(ROOT)
    tree = subprocess.check_output(["git", "rev-parse", "HEAD^{tree}"], text=True).strip()
    name = f"release-{pr['number']}-{pr['head']['sha']}-{tree}"
    directory = ROOT / "dist"
    if mode == "assemble":
        if pr["merged"] or event["action"] not in ("opened", "synchronize", "reopened"):
            fail("expected an open release PR")
        subprocess.run(["git", "archive", "--format=tar.gz", f"--prefix=teburu-{version}/",
                        "-o", directory / f"teburu-{version}-source.tar.gz", "HEAD"], check=True)
        subprocess.run([sys.executable, "scripts/release_artifacts.py", "all", "--tag", tag], check=True)
        verify(directory, version)
    elif mode == "restore":
        commit = subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip()
        if event["action"] != "closed" or not pr["merged"] or commit != pr["merge_commit_sha"]:
            fail("expected the merged release commit")
        merged = api(f"repos/{repo}/commits/{commit}")["commit"]
        if not merged["verification"]["verified"] or merged["tree"]["sha"] != tree:
            fail("release requires a verified merge commit with the tested tree")
        restore(repo, pr, name, directory, version)
    else:
        fail("expected assemble or restore")
    with open(os.environ["GITHUB_OUTPUT"], "a") as output:
        print(f"artifact={name}\ntag={tag}", file=output)


if __name__ == "__main__":
    main(sys.argv[1])
