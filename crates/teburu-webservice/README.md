# Teburu example webservice wrapper

**Status:** example-only reference wrapper (non-gating for 1.0). It exposes the
native `teburu` Rust runtime over a tiny synchronous HTTP/1.1 JSON API so apps
can see how the library maps to a hosted service. It contains **no calculation
logic**: every endpoint delegates to the `teburu` facade. It is not hardened for
public internet exposure (no authentication/TLS/rate limiting beyond the
documented request limits); put it behind your own gateway for real use.

- **License:** AGPL-3.0-or-later. The AGPL §13 source offer is served at
  `GET /` and `GET /source-offer` and links to
  <https://github.com/icepuma/teburu-dev>.
- **Schema/contract:** [`docs/schema/webservice-v1.md`](../../docs/schema/webservice-v1.md)
  and `GET /v1/schema`.
- **No ambient I/O:** sessions are in memory only; the wrapper does not read or
  write files, make outbound network calls, or use a database. Hosts decide
  where exported bundles/workbooks live.

## Run locally

From the repository root:

```bash
cargo run --locked -p teburu-webservice
# or bind elsewhere:
TEBURU_WS_BIND=127.0.0.1:9090 cargo run --locked -p teburu-webservice
# or:
cargo run --locked -p teburu-webservice -- --bind 127.0.0.1:9090
```

Then:

```bash
curl -s http://127.0.0.1:8080/health
curl -s http://127.0.0.1:8080/source-offer
curl -s http://127.0.0.1:8080/v1/schema
```

Environment variables and limits:

| Variable | Default | Meaning |
|---|---:|---|
| `TEBURU_WS_BIND` | `127.0.0.1:8080` | Listen address (`--bind` overrides) |
| `TEBURU_WS_MAX_BODY_BYTES` | `16777216` (16 MiB) | Maximum request body (also bounds Base64 workbook/bundle payloads) |
| `TEBURU_WS_MAX_HEADER_BYTES` | `16384` (16 KiB) | Maximum HTTP request line + headers |
| `TEBURU_WS_MAX_SESSIONS` | `64` | Maximum live in-memory sessions (`503` beyond limit) |
| `TEBURU_WS_REQUEST_TIMEOUT_SECONDS` | `15` | Per-connection read/write timeout |

HTTP/1.1 uses `Content-Length` only (no chunked transfer encoding); each
response closes the connection. Oversized bodies return `413`, malformed JSON
or schema errors return `400`, unknown session/endpoint returns `404`, wrong
method on a known path returns `405`, and runtime/validation failures return
`422` with `{ "schema": "teburu.webservice.error.v1", "error": { "code", "message" } }`.

## Docker

Build from the repository root (the build context must include the workspace):

```bash
docker build -f crates/teburu-webservice/Dockerfile -t teburu-webservice-example .
docker run --rm -p 8080:8080 teburu-webservice-example
# open http://127.0.0.1:8080/source-offer
```

The image runs as a non-root user, binds `0.0.0.0:8080` inside the container,
contains no workbook data, and serves only the in-memory example API and the
AGPL source-offer page.

## Endpoint summary

All JSON responses are canonical compact JSON (`teburu_wire::json`) with
versioned `schema`/`schema_version` headers. Full request/response shapes and
examples are in [`docs/schema/webservice-v1.md`](../../docs/schema/webservice-v1.md).

| Method | Path | Purpose |
|---|---|---|
| `GET` | `/`, `/source-offer` | AGPL §13 source-offer HTML page |
| `GET` | `/health` | Health/version/source-offer JSON |
| `GET` | `/v1/schema` | Endpoint/schema/limit discovery JSON |
| `POST` | `/v1/sessions` | Import workbook bytes (`workbook_base64`) or bundle (`bundle_base64`, `bundle_format`: `json`/`zip`) with optional `manifest`; creates an in-memory runtime session and registers demo workflows |
| `GET` | `/v1/sessions/{id}` | Canonical `teburu.runtime.session-summary.v1` |
| `DELETE` | `/v1/sessions/{id}` | Delete session |
| `GET` | `/v1/sessions/{id}/snapshot` | Canonical `teburu.runtime.session-snapshot.v1` |
| `POST` | `/v1/sessions/{id}/validate` | Validation report (`teburu.runtime.validation.v1`); optional `{ "mode": "full"|"static_only", "policy": "strict"|"lenient" }` |
| `POST` | `/v1/sessions/{id}/inputs` | Set named/cell inputs using `teburu.runtime.inputs.v1`; returns session snapshot |
| `POST` | `/v1/sessions/{id}/recalc` | Optional `{ "apply_defaults": bool }`; recalculates and returns `teburu.webservice.recalc.v1` with summary + snapshot |
| `POST` | `/v1/sessions/{id}/run` | `{ "workflow": "prompt"|"form"|"message"|"vfs"|"http"|"environment"|"clipboard"|"host_object"|"external_data"|"custom" }`; returns snapshot (may be `input_required`/`capability_required`) |
| `POST` | `/v1/sessions/{id}/responses/inputs` | `{ "responses": [InputResponseDto...] }` or `{ "declines": ["id"] }`; resumes workflow, returns snapshot |
| `POST` | `/v1/sessions/{id}/responses/capabilities` | `{ "results": [{ "id", "result": CapabilityResultDto }] }` or `{ "declines": ["id"] }`; resumes workflow, returns snapshot |
| `POST` | `/v1/sessions/{id}/reset` | Reset session overlays/results/pending run; returns snapshot |
| `GET` | `/v1/sessions/{id}/export?format=json|zip|graph-json` | Lossless bundle export (JSON, deterministic ZIP, or read-only graph-only JSON) |
| `POST` | `/v1/sessions/{id}/emit` | Emit the session base document as OOXML bytes (F0 byte-identical when unmodified) |

Input/capability request/response DTOs are the existing versioned runtime wire
schemas (`docs/schema/runtime-v1.md`), so prompts, forms, message-button
responses, VFS/HTTP/environment/clipboard/host-object/external-data/custom
capability results, and blob/date/matrix values round-trip without a second
JSON dialect. Workflows are deterministic demo fixtures copied from the CLI
examples to exercise suspend/resume; the wrapper itself performs no
calculation.

## Smoke tests

```bash
cargo test --locked -p teburu-webservice
```

Integration tests in `tests/smoke.rs` start the server on an ephemeral
`127.0.0.1` port and cover import, manifest binding, validate, input batch,
recalc/output read, bundle export/import, emit F0 byte equality, workflow
input/capability suspend/resume, reset/delete, request limits, and the AGPL
source-offer page.
