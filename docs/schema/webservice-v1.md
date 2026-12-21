# Teburu Example Webservice HTTP Schema — `webservice-v1`

- **Status:** Example-only reference contract (non-gating for 1.0); implemented by
  `crates/teburu-webservice` (`teburu-webservice` binary/library).
- **Related:** [runtime-v1.md](./runtime-v1.md), [bundle-v1.md](./bundle-v1.md),
  [ADR-0008](../adr/0008-license-and-webservice.md),
  [docs/RELEASE.md](../RELEASE.md), [crates/teburu-webservice/README.md](../../crates/teburu-webservice/README.md).
- **Scope:** Thin in-memory HTTP/1.1 wrapper around the native `teburu` facade.
  No calculation logic, no database, no filesystem persistence, no outbound
  network calls, no ambient clock/RNG. Every workbook operation delegates to
  `teburu::Runtime`, `ImportedWorkbook`/bundle helpers, and `teburu-ooxml`
  emission.

## 1. Transport, discovery, and limits

- **Base path:** `/`; requests use HTTP/1.1 with `Content-Length` (chunked
  `Transfer-Encoding` is rejected with `400`). Every response closes the
  connection.
- **Sequential example server:** the native runtime holds non-`Send` host/VBA
  handles, so the example serves connections sequentially; production hosts can
  run one runtime per worker/process.
- **JSON encoding:** compact canonical JSON via `teburu_wire::json` (sorted
  object keys, finite numbers, no trailing newline). Binary responses (`emit`,
  `export?format=zip`) use raw bytes with their own content types.
- **Limits (configurable via env/`ServerConfig`):** request body `16 MiB`
  (`TEBURU_WS_MAX_BODY_BYTES`), header block `16 KiB`
  (`TEBURU_WS_MAX_HEADER_BYTES`), live sessions `64`
  (`TEBURU_WS_MAX_SESSIONS`), per-connection read/write timeout `15 s`
  (`TEBURU_WS_REQUEST_TIMEOUT_SECONDS`).
- **Discovery:** `GET /v1/schema` returns `teburu.webservice.schema.v1` with the
  active limits, schema identifiers, source-offer URL, and endpoint list.
- **AGPL §13 source offer:** `GET /` and `GET /source-offer` return an HTML page
  linking to `https://github.com/icepuma/teburu-dev` and AGPL-3.0-or-later.

### Error envelope

All non-2xx responses use:

```json
{
  "schema": "teburu.webservice.error.v1",
  "schema_version": 1,
  "error": { "code": "invalid_request", "message": "..." }
}
```

| Status | Example codes | Meaning |
|---:|---|---|
| `400` | `invalid_request`, `schema` | Malformed HTTP/JSON, invalid manifest/input/response DTO, unsupported option |
| `404` | `not_found` | Unknown session or endpoint |
| `405` | `method_not_allowed` | Known path with unsupported method |
| `413` | `payload_too_large` | Header/body exceeds configured limit |
| `422` | `ooxml`, `bundle`, `runtime`, `runtime_wire`, `workbook`, `document`, `evaluation`, `vba` | Valid request rejected by the runtime/facade |
| `503` | `session_limit` | Maximum live sessions reached; delete a session first |

## 2. Discovery endpoints

### `GET /health` → `teburu.webservice.health.v1`

```json
{
  "schema": "teburu.webservice.health.v1",
  "schema_version": 1,
  "status": "ok",
  "service": "teburu-webservice-example",
  "version": "0.1.0",
  "source_offer": "https://github.com/icepuma/teburu-dev"
}
```

### `GET /` and `GET /source-offer`

`text/html; charset=utf-8` AGPL source-offer page containing the license and
repository URL.

### `GET /v1/schema` → `teburu.webservice.schema.v1`

Returns `schema`, `schema_version`, `source_offer`, `license`, active `limits`,
`schema` references (manifest, inputs, protocol, snapshot, validation, bundle),
and the `endpoints` array.

## 3. Session import (`POST /v1/sessions`)

Request schema `teburu.webservice.create-session.v1` (JSON object, unknown fields
rejected):

```json
{
  "workbook_base64": "<strict RFC 4648 Base64 .xlsx/.xlsm bytes>",
  "manifest": { "schema": "teburu.runtime.manifest.v1", "...": "..." }
}
```

or bundle import:

```json
{
  "bundle_base64": "<strict Base64 bundle bytes>",
  "bundle_format": "json",
  "manifest": { "schema": "teburu.runtime.manifest.v1", "...": "..." }
}
```

- Exactly one of `workbook_base64` or `bundle_base64` is required.
- `bundle_format` is optional with `bundle_base64`: `"json"` (default, canonical
  single-file bundle JSON) or `"zip"` (deterministic bundle ZIP container).
- `manifest` is optional; omitted/null uses an empty
  `teburu.runtime.manifest.v1` manifest. The object is validated through the
  canonical runtime wire decoder (unknown fields and invalid targets reject with
  `400`/`422`).
- Successful creation (`201`) returns `teburu.webservice.session.v1`:

```json
{
  "schema": "teburu.webservice.session.v1",
  "schema_version": 1,
  "session_id": "s1",
  "source": "workbook",
  "state": "ready",
  "f0_eligible": true,
  "manifest": { "schema": "teburu.runtime.manifest.v1", "...": "..." },
  "workflows": ["prompt", "form", "message", "vfs", "http", "environment", "clipboard", "host_object", "external_data", "custom"],
  "summary": { "schema": "teburu.runtime.session-summary.v1", "...": "..." }
}
```

Sessions are in memory only. `GET /v1/sessions/{id}` returns
`teburu.runtime.session-summary.v1`; `GET /v1/sessions/{id}/snapshot` returns
`teburu.runtime.session-snapshot.v1`; `DELETE /v1/sessions/{id}` returns
`teburu.webservice.session-deleted.v1`.

## 4. Validation (`POST /v1/sessions/{id}/validate`)

Request schema `teburu.webservice.validate-request.v1` (empty body or `{}` uses
defaults; unknown fields rejected):

```json
{ "mode": "full", "policy": "strict" }
```

- `mode`: `"full"` (default) or `"static_only"` (alias `"static"`).
- `policy`: `"strict"` (default) or `"lenient"`.

Response: canonical `teburu.runtime.validation.v1` report.

## 5. Runtime inputs, recalculation, and workflows

### `POST /v1/sessions/{id}/inputs`

Request: canonical `teburu.runtime.inputs.v1` document (same DTO as CLI/facade):

```json
{
  "schema": "teburu.runtime.inputs.v1",
  "schema_version": 1,
  "inputs": {
    "quantity": { "kind": "number", "value": 10.0 },
    "price": { "kind": "number", "value": 50.0 }
  },
  "cells": []
}
```

Applies named inputs and direct cell overlays atomically through the runtime
(no calculation in the wrapper). Response: `teburu.runtime.session-snapshot.v1`
with `dirty`/input state updated.

### `POST /v1/sessions/{id}/recalc`

Request schema `teburu.webservice.recalc-request.v1` (optional body):

```json
{ "apply_defaults": false }
```

Calls `Runtime::recalculate()` (after `apply_input_defaults()` when requested)
and returns `teburu.webservice.recalc.v1`:

```json
{
  "schema": "teburu.webservice.recalc.v1",
  "schema_version": 1,
  "recalc": {
    "evaluated": 5,
    "evaluated_this_pass": 5,
    "dirty_cells": 5,
    "changed": 5,
    "spill_count": 0,
    "error_cells": 0,
    "generation": 1,
    "epoch": 1,
    "full": true,
    "fresh": true,
    "working_revision": 1
  },
  "session": { "schema": "teburu.runtime.session-snapshot.v1", "...": "..." }
}
```

### `POST /v1/sessions/{id}/run`

Request schema `teburu.webservice.run-request.v1`:

```json
{ "workflow": "prompt" }
```

Runs a registered demo workflow (`prompt`, `form`, `message`, `vfs`, `http`,
`environment`, `clipboard`, `host_object`, `external_data`, `custom`). Response:
`teburu.runtime.session-snapshot.v1`; state may be `input_required` or
`capability_required` with typed `pending_inputs`/`pending_capabilities` in
canonical runtime protocol DTOs (`teburu.runtime.protocol.v1` shapes embedded in
the snapshot).

### `POST /v1/sessions/{id}/responses/inputs`

Request schema `teburu.webservice.input-responses.v1`:

```json
{
  "responses": [
    { "id": "prompt", "value": { "kind": "text", "value": "hello" } }
  ]
}
```

or `{ "declines": ["prompt"] }` (provide either `responses` or `declines`).
Converts DTOs with `InputResponseDto::to_response`, calls
`Runtime::provide_inputs`/`decline_input`, and returns a session snapshot.

### `POST /v1/sessions/{id}/responses/capabilities`

Request schema `teburu.webservice.capability-responses.v1`:

```json
{
  "results": [
    {
      "id": "vfs",
      "result": {
        "kind": "vfs",
        "result": { "kind": "data", "data_base64": "aGVsbG8=" }
      }
    }
  ]
}
```

or `{ "declines": ["vfs"] }`. Uses `CapabilityResultDto::to_result`, calls
`Runtime::provide_capability_results`/`decline_capability`, and returns a
session snapshot.

### `POST /v1/sessions/{id}/reset`

Resets overlays/results/pending run via `Runtime::reset`; returns a session
snapshot.

## 6. Export and emit

### `GET /v1/sessions/{id}/export?format=...`

- `format=json` (default): canonical single-file `teburu.bundle.v2` JSON
  (`manifest.schema = "teburu.bundle.v2"`, `manifest.kind = "full"`).
- `format=zip`: deterministic ZIP container (`application/zip`), decodable with
  `bundle_format: "zip"` on session import.
- `format=graph-json`: read-only graph-only projection JSON
  (`manifest.kind = "graph_only"`).

### `POST /v1/sessions/{id}/emit`

Emits the session base document through `teburu::bundle::emit_document_default`
and returns raw OOXML bytes with content type
`application/vnd.openxmlformats-officedocument.spreadsheetml.sheet`. Response
headers include `X-Teburu-F0-Byte-Identical` and `X-Teburu-Output-Sha256`.
Unmodified sessions return F0 byte-identical original bytes.

## 7. Smoke-test coverage and non-goals

`crates/teburu-webservice/tests/smoke.rs` starts the server on an ephemeral
`127.0.0.1` port and exercises: health/schema/source-offer, workbook import with
manifest, validation, input batch, recalc/outputs, JSON/ZIP/graph export,
bundle re-import, F0 emit byte equality, input/capability workflow
suspend/resume, reset/delete, malformed JSON, unknown endpoint/method, body and
session limits.

Non-goals for this example wrapper: authentication, TLS termination, streaming
uploads, concurrency/multi-tenant isolation, persistence, VBA upload endpoints,
and production rate limiting. It is non-gating for 1.0 and exists to demonstrate
the native runtime API over HTTP.
