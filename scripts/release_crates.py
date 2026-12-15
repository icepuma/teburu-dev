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

# https://crates.io/data-access permits one API request per second.
REQUEST_INTERVAL = 1.0
_next_request = 0.0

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


class UploadLimit:
    """One local token bucket per account limit in https://crates.io/docs/rate-limits."""

    def __init__(self, burst, interval):
        self.burst = burst
        self.interval = interval
        self.tokens = burst
        self.refill = None

    def wait(self):
        if self.refill is not None:
            now = time.monotonic()
            if not self.tokens and now < self.refill:
                delay = self.refill - now
                print(f"Waiting {delay:.1f}s for the next crates.io upload slot.", flush=True)
                time.sleep(delay)
                now = self.refill
            if now >= self.refill:
                count = 1 + int((now - self.refill) // self.interval)
                self.tokens = min(self.burst, self.tokens + count)
                self.refill += count * self.interval
        self.tokens -= 1

    def accepted(self):
        # Start the first refill after the server accepts the first upload.
        if self.refill is None:
            self.refill = time.monotonic() + self.interval

    def throttled(self):
        # Other runs on the same account may already have spent the burst.
        self.tokens = 0
        self.refill = None


def retry_delay(value, fallback):
    if not value:
        return fallback
    try:
        if value.isdecimal():
            return int(value)
        return max(0, parsedate_to_datetime(value).timestamp() - time.time())
    except (ValueError, OverflowError):
        return fallback


def registry(path, body=None, *, limit=None):
    global _next_request
    # Use one fixed HTTPS origin. Never forward a token on redirects or reads.
    headers = {"User-Agent": f"Teburu release ({REPO_URL})"}
    if body is not None:
        headers["Authorization"] = os.environ["CARGO_REGISTRY_TOKEN"]
        headers["Content-Type"] = "application/octet-stream"
    for attempt in range(5):
        remaining = _next_request - time.monotonic()
        if remaining > 0:
            time.sleep(remaining)
        _next_request = time.monotonic() + REQUEST_INTERVAL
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
            if attempt == 4:
                break
            if limit:
                limit.throttled()
            wait = retry_delay(response.getheader("Retry-After"), limit.interval if limit else REQUEST_INTERVAL)
            print(f"Registry rate limit. Retry in {wait:.0f} seconds.", flush=True)
            _next_request = max(_next_request, time.monotonic() + wait)
            continue
        if response.status != 200:
            fail(f"crates.io {path}: HTTP {response.status}: {data[:500]!r}")
        result = json.loads(data)
        if "errors" in result:
            fail(f"crates.io {path}: {result['errors']}")
        return result
    fail("registry rate limit persists. Rerun the failed job later.")


def published(name, version, digest):
    """Return None for a new name, False for a new version, True for an exact match."""
    result = registry(name)
    if result is None:
        return None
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
    new_crates = UploadLimit(5, 600)
    updates = UploadLimit(30, 60)
    requests = {}
    for name in CRATES:
        path = directory / f"{name}-{version}.crate"
        body = payload(path, name, version)
        digest = hashlib.sha256(path.read_bytes()).hexdigest()
        state = published(name, version, digest)
        if state is not True:
            requests[name] = (body, digest, new_crates if state is None else updates)
    print(f"Checked {len(CRATES)} crates. Pending: {', '.join(requests)}", flush=True)
    if not upload:
        return
    if not os.getenv("CARGO_REGISTRY_TOKEN"):
        fail("missing crates.io publishing token")
    for name, (body, digest, limit) in requests.items():
        limit.wait()
        print(f"Publishing {name} {version}", flush=True)
        registry("new", body, limit=limit)
        limit.accepted()
        # Bound polling by elapsed time, including slow registry responses.
        deadline = time.monotonic() + 150
        while time.monotonic() < deadline:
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
