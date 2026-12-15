"""Publish the exact Cargo dry-run archives in dependency order."""

from email.utils import parsedate_to_datetime
import hashlib
import http.client
import json
import os
import struct
import sys
import tarfile
import time
import tomllib

from release_artifacts import ROOT, REPO_URL, fail, load_versions

# Include dev dependencies, since they must resolve for users running package tests.
CRATES = (
    "teburu-core", "teburu-formula", "teburu-graph", "teburu-calc",
    "teburu-functions", "teburu-runtime", "teburu-vba", "teburu-wire",
    "teburu-ooxml", "teburu-testkit", "teburu", "teburu-cli", "teburu-wasm",
)


def payload(path, name, version):
    """Frame the registry request without unpacking or rebuilding the crate."""
    prefix = f"{name}-{version}/"
    with tarfile.open(path, "r:gz") as archive:
        manifest = tomllib.loads(archive.extractfile(prefix + "Cargo.toml").read().decode())
        package = manifest["package"]
        if (package["name"], package["version"], package["repository"]) != (name, version, REPO_URL):
            fail(f"unexpected package in {path}")
        for table in ("dependencies", "dev-dependencies", "build-dependencies"):
            for dep in manifest.get(table, {}):
                if dep in CRATES and CRATES.index(dep) >= CRATES.index(name):
                    fail(f"{dep} must precede {name}")
        # crates.io reads dependencies, features and package fields from the
        # normalized Cargo.toml. The README is supplied separately by Cargo.
        metadata = {"name": name, "vers": version}
        if readme := package.get("readme"):
            metadata["readme_file"] = readme
            metadata["readme"] = archive.extractfile(prefix + readme).read().decode()
    header = json.dumps(metadata).encode()
    data = path.read_bytes()
    return struct.pack("<I", len(header)) + header + struct.pack("<I", len(data)) + data


def retry_delay(value):
    if not value:
        return 600
    if value.isdecimal():
        return max(1, int(value))
    return max(1, parsedate_to_datetime(value).timestamp() - time.time() + 1)


def registry(path, body=None):
    # Use one fixed HTTPS origin. Never forward a token on redirects or reads.
    headers = {"User-Agent": f"Teburu release ({REPO_URL})"}
    if body is not None:
        headers["Authorization"] = os.environ["CARGO_REGISTRY_TOKEN"]
        headers["Content-Type"] = "application/octet-stream"
    for _ in range(5):
        conn = http.client.HTTPSConnection("crates.io", timeout=90)
        try:
            conn.request("GET" if body is None else "PUT", "/api/v1/crates/" + path, body, headers)
            response = conn.getresponse()
            data = response.read()
        finally:
            conn.close()
        if response.status == 404 and body is None:
            return None
        if response.status == 429:
            wait = retry_delay(response.getheader("Retry-After"))
            print(f"Registry rate limit. Retry in {wait:.0f} seconds.", flush=True)
            time.sleep(wait)
            continue
        if response.status != 200:
            fail(f"crates.io {path}: HTTP {response.status}: {data[:500]!r}")
        result = json.loads(data)
        if "errors" in result:
            fail(f"crates.io {path}: {result['errors']}")
        return result
    fail("registry rate limit persists. Rerun the failed job later.")


def published(name, version, digest):
    result = registry(name)
    time.sleep(1.1)
    if result is None:
        return False
    if result["crate"]["name"] != name or result["crate"]["repository"] != REPO_URL:
        fail(f"crate name conflict: {name}")
    for item in result["versions"]:
        if item["num"] == version:
            if item["yanked"] or item["checksum"] != digest:
                fail(f"{name} {version} is yanked or has different bytes")
            return True
    if version == "0.1.0":
        fail(f"initial crate name already in use: {name}")
    return False


def publish(directory, version, upload):
    requests = {}
    for name in CRATES:
        path = directory / f"{name}-{version}.crate"
        body = payload(path, name, version)
        digest = hashlib.sha256(path.read_bytes()).hexdigest()
        if not published(name, version, digest):
            requests[name] = (body, digest)
    print(f"Checked {len(CRATES)} crates. Pending: {', '.join(requests)}", flush=True)
    if not upload:
        return
    if not os.getenv("CARGO_REGISTRY_TOKEN"):
        fail("missing crates.io publishing token")
    for name, (body, digest) in requests.items():
        print(f"Publishing {name} {version}", flush=True)
        registry("new", body)
        for _ in range(30):
            time.sleep(5)
            if published(name, version, digest):
                break
        else:
            fail(f"could not confirm {name} {version} on crates.io")


if __name__ == "__main__":
    version, _ = load_versions(ROOT)
    if sys.argv[1:] == ["check"]:
        publish(ROOT / "target/package/tmp-registry", version, False)
    elif sys.argv[1:] == ["publish"]:
        publish(ROOT / "dist", version, True)
    else:
        fail("expected check or publish")
