# Contract fixtures

Language-neutral request/response fixtures for the DeepL API, derived from the
official [OpenAPI spec](https://github.com/DeepLcom/openapi). They pin the wire
contract (exact field names and enum values) that every DeepL SDK must satisfy,
so the Rust and Haskell clients are checked against one shared source of truth.

The same `index.json` is vendored identically in each SDK repo. Each repo is
self-contained — matching the official DeepL SDK family, which don't share a
cross-repo fixtures dependency — so apply any edit to **both** copies and keep
them byte-identical.

## `index.json`

```jsonc
{
  "version": 1,
  "retry_policy": {           // canonical retry constants, as data
    "base_ms": 500,
    "multiplier": 2.0,
    "jitter": "full",         // full-jitter exponential backoff
    "max_attempts": 5,
    "per_delay_cap_ms": 30000 // ceiling on a single backoff delay
  },
  "fixtures": [ /* … */ ]
}
```

`per_delay_cap_ms` bounds **each individual backoff delay**, not the aggregate
retry time — matching the official DeepL SDKs, whose backoff is capped per
attempt (e.g. deepl-python's `BACKOFF_MAX`) with no total-time budget. So with
`max_attempts: 5` a client makes at most 5 attempts, each preceded by a jittered
delay of at most 30 s; there is deliberately no overall retry-time ceiling.

### Fixture object

| Field | Meaning |
|---|---|
| `name` | Unique identifier; tests select fixtures by name. |
| `kind` | `json` (single response), `sequence` (ordered responses, replayed once each then `500`), `multipart` (document upload — `request.multipart.fields` are form fields, `request.multipart.file_field` is the file part name; the body is not byte-compared), `binary` (document result — `response.body_text` holds the bytes as UTF-8 text, since JSON can't carry raw binary). |
| `expect_category` | For error fixtures, the typed error the SDK must map to: one of `auth`, `too_many_requests`, `quota`, `api`, `network`. |
| `request` | `{ method, path, query?, body? }` — the call the SDK is expected to make. `body` pins the serialized request (field names + enum values). |
| `response` | `{ status, headers?, body? }` for `kind: json`. |
| `responses` | Ordered `[{ status, headers?, body? }]` for `kind: sequence`; a stateful stub returns each in turn, then `500`. |

Tests assert both directions: the SDK serializes a documented call to exactly
`request.body`, and decodes `response.body` into its typed DTOs.
