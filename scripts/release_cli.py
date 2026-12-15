"""Package a native CLI and test the executable from the archive."""

import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import tempfile

from release_artifacts import ROOT, fail, generate_source_offer, load_versions

EXE = "teburu.exe" if os.name == "nt" else "teburu"
TARGETS = (
    "x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl",
    "x86_64-apple-darwin", "aarch64-apple-darwin",
    "x86_64-pc-windows-msvc", "aarch64-pc-windows-msvc",
)


def archive_name(version, target):
    suffix = "zip" if "windows" in target else "tar.gz"
    return f"teburu-{version}-{target}.{suffix}"


def smoke(binary, version, work):
    def run(*args, expected=0):
        result = subprocess.run([binary, *args], cwd=work, stdout=subprocess.PIPE, text=True)
        if result.returncode != expected:
            fail(f"{args} returned {result.returncode}: {result.stdout}")
        return result.stdout.strip()

    if run("--version") != f"teburu {version}":
        fail("wrong CLI version")
    run("--help")
    book = ROOT / "fixtures/wild/demo-set-1/opencalc/minimal.xlsx"
    if json.loads(run("info", book))["capabilities"]["worksheet_count"] != 1:
        fail("unexpected worksheet count")
    run("emit", book, "--output", "copy.xlsx")
    run("bundle", "export", book, "--format", "zip", "--output", "book.zip")
    run("bundle", "import", "book.zip", "--output", "restored.xlsx")
    if any((work / name).read_bytes() != book.read_bytes() for name in ("copy.xlsx", "restored.xlsx")):
        fail("workbook bytes changed")

    fixtures = ROOT / "crates/teburu-wasm/tests/fixtures"
    inputs = {"quantity": {"kind": "number", "value": 5}, "price": {"kind": "number", "value": 4}}
    (work / "inputs.json").write_text(json.dumps({
        "schema": "teburu.runtime.inputs.v1", "schema_version": 1, "inputs": inputs,
    }))
    # The quote fixture also contains an intentional division by zero.
    result = run("run", fixtures / "quote.xlsx", "--manifest", fixtures / "quote-manifest.json",
                 "--inputs", "inputs.json", expected=1)
    outputs = json.loads(result)["outputs"]
    if outputs["total"]["value"] != 20 or outputs["broken"]["value"] != "#DIV/0!":
        fail("unexpected quote outputs")


def package(target, binary, output):
    version, _ = load_versions(ROOT)
    machine = platform.machine().lower()
    arch = {"amd64": "x86_64", "arm64": "aarch64"}.get(machine, machine)
    if target not in TARGETS or not target.startswith(arch + "-") or platform.system().lower() not in target:
        fail(f"{target} requires a matching native runner")
    if "linux" in target:
        elf = subprocess.check_output(["readelf", "-hlWd", binary], text=True)
        if "INTERP" in elf or "(NEEDED)" in elf:
            fail("Linux binary is not static")
    if sys.platform == "darwin":
        subprocess.run(["lipo", binary, "-verify_arch", machine], check=True)
        deps = subprocess.check_output(["otool", "-L", binary], text=True)
        for line in deps.splitlines()[1:]:
            if not line.strip().startswith(("/usr/lib/", "/System/Library/")):
                fail(f"unexpected macOS dependency {line}")
    if os.name == "nt":
        # A Windows ARM runner can also execute x64 binaries under emulation.
        with binary.open("rb") as stream:
            stream.seek(0x3c)
            stream.seek(int.from_bytes(stream.read(4), "little") + 4)
            if int.from_bytes(stream.read(2), "little") != {"x86_64": 0x8664, "aarch64": 0xaa64}[arch]:
                fail("wrong Windows executable architecture")
    name = f"teburu-{version}-{target}"
    output.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as temp:
        stage = Path(temp) / name
        stage.mkdir()
        shutil.copy(binary, stage / EXE)
        for doc in ("LICENSE", "README.md"):
            shutil.copyfile(ROOT / doc, stage / doc)
        generate_source_offer(ROOT, stage / "SOURCE-OFFER.md")
        archive = shutil.make_archive(str(output / name), "zip" if os.name == "nt" else "gztar",
                                      temp, name)
        work = Path(temp) / "test"
        shutil.unpack_archive(archive, work)
        for item in stage.iterdir():
            if (work / name / item.name).read_bytes() != item.read_bytes():
                fail(f"archive mismatch: {item.name}")
        smoke(work / name / EXE, version, work)


if __name__ == "__main__":
    target = sys.argv[1]
    package(target, ROOT / "target" / target / "release" / EXE, ROOT / "dist")
