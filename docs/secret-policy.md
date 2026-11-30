# Shared AAC secret policy

The canonical packaged resource is `config/secret-policy.json`. The one shared implementation uses
this data; Status has compatibility exports and no private pattern list. The policy retains the reader/native
union, Basic/Token/Digest forms, URL userinfo (including undotted/internal hosts), and a generic
`sk-` suffix of **20 or more characters**. Scheme-less `user:password@host[:port]` is also
refused, as are `x-api-key`, `api-key` and `token` keys. More specific legacy prefixes retain their protections.

## Where the policy lives

`config/secret-policy.json` is the one packaged resource; `native/shared/secret_policy.rs` is the
one implementation, included by `aac-store` (`aac_store::secret_policy`) and `aac-status`. Every
`find_secret` returns a fixed kind or `None`; the detector never returns matched credential text.
The corpus in `tests/fixtures/secret-policy-cases.json` is the only place expected outcomes live.

AAC store exports `aac_store::secret_policy::{load_secret_policy, find_secret, find_secret_in,
SECRET_POLICY_PATH}`. `aac_store::report_secret` remains a compatibility alias.

Other native crates can consume the shared module without a database dependency. In
`native/<crate>/src/lib.rs`:

```rust
#[path = "../../shared/secret_policy.rs"]
pub mod secret_policy;
```

The shared implementation is `native/shared/secret_policy.rs`. It needs `serde` with `derive`,
`serde_json`, and `regex` with `std`, `perf` and `unicode-case` (or regex's default features).
`load_secret_policy()` returns immutable cached JSON; both finding functions return a fixed kind
or `None`. Package/build fingerprints must include the shared Rust file and JSON resource.

## Reusable parity corpus

`tests/fixtures/secret-policy-cases.json` holds synthetic `{name, doc, secret}` cases; `secret` is the
one expected kind or `null`. There is no per-case exception: the Rust corpus tests refuse a case
with any other key and read the JSON with `include_str!`. The file is included in source packaging.

JSON-looking strings (trimmed text starting with `{` or `[`) fail closed if parsing fails, with
`unparseable embedded JSON`. Quoted embedded JSON also fails closed on parse failure. Text
Rust's parser rejects (lone surrogates, overflowing numbers, nesting past 127 levels) is
unparseable in TypeScript too (`nativeUnreadable`), with the same reason. Work-budget exhaustion
also refuses the value. Invalid embedded text never
falls through to persistence. This also refuses leading Markdown such as `[link](url)`; prose
that does not start with an object/array opener is still checked as text. Keep expected outcomes independent of the detector.

The corpus covers the reader and legacy native lists, shorter boundaries, authorization families,
embedded/escaped text and ordinary prose. Persistence tests also verify that a rejected batch with
a valid preceding item changes neither ledger bytes, compressed content nor history.

Finding kinds are intentional: an email finding is distinct from a credential finding. When
replacing a legacy boolean wrapper, preserve legitimate field-specific identity handling rather
than dropping attribution. Do not create another token threshold list. Keep the parity corpus when
retiring the legacy implementation used by the generated native comparison.
