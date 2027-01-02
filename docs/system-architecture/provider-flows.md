# AI Account Center Provider Usage Flows

The account dashboard consumes existing authenticated account sources rather
than provisioning logins or routing AI prompts. Source boundaries are owned by
the [native producer](../../crates/aac-http/src/account_usage/producer.rs) and
the [collection bridge](../../crates/aac-http/src/collection.rs).

| Source | Retained owner |
| --- | --- |
| Native Codex quota | [Rust failover collector](../../crates/aac-agent/src/failover/core.rs) |
| Native Claude quota | [Rust Claude reader](../../crates/aac-agent/src/claude_usage/) |
| Additional desktop/plan usage | [Rust provider adapters](../../crates/aac-agent/src/failover_additional/) |
| Pasted Qwen/OpenCode/Muse web sessions | [Rust readers](../../crates/aac-agent/src/web_session/) and [write-only store](../../crates/aac-files/src/web_session.rs) |
| Historical observations | [Analytics writers](../../crates/aac-http/src/analytics_writers/) |

Credentials, browser sessions and private capsules stay on their configured
owner host. Existing approved SSH aliases are transport configuration, not an
invitation to create new grants or move raw credentials to the dashboard.
Retired browser extensions and native-messaging hosts are no longer shipped or installed.

Claude Desktop on Windows now keeps its Store default profile under
`AppData/Local/Claude-Data/claude_pzs8sxrjxfjjc`. Both the live reader and verified
fallback inventory resolve the former Store default path to that directory when
it exists, so existing manifests survive the relocation. The current directory
remains authoritative even when signed out or unreadable; an older login is not
retried. Named and custom profile paths stay bound to their configured folders.
The server-selected profile keeps its binding when a stale remote manifest points
another profile at the same folder. Access failures remain unavailable for the
affected selectors. Readers recheck the effective folder before provider reads
and publication, discarding superseded credentials if relocation occurs during
collection. Live email, account UUID and organization verification still precede
quota reads. Canonical path aliases share the selected binding, and a provider's
rate-limit cooldown survives a folder change even when its quota is discarded.

All quota providers share [verified usage fallback](../../crates/aac-http/src/account_usage/coordinator.rs).
The configured primary source is tried first. A failed or unreachable source can
use an existing sign-in on another configured Mac, Windows, Ubuntu or Nas1
computer only when its provider account identity matches. Identity includes the
provider workspace/organization or credential fingerprint where required; labels
and email alone do not bind unrelated accounts. A first-ever source with no
known identity cannot be recovered by guessing from a peer's current login.

Muse portal usage is bound to the exact selected team and account in each
computer's own verified browser capsule. The same email or subscription tier
does not prove that two computers selected the same team. A Muse sign-in without
that capsule can supply native quota only for the exact matching device
credential; native quota does not identify a portal team and is not mixed with
portal quota. Existing Analytics history has no Muse team binding, so a cold
deployment cannot use it to authorize fallback. The configured primary must first
establish a verified scope; later failures can retain that scope's dated reading.
An explicit owner-private Muse peer grant can associate an exact native device
credential on a named computer with that established account. This is user-owned
configuration, never an inference from a matching email or plan. The coordinator
then accepts the native subscription's complete reading, identifies its source,
and preserves unknown native counters as unknown. Scope changes, credential
changes and revocation cannot reuse that grant. See the
[Rust Muse reader](../../crates/aac-agent/src/failover_additional/muse.rs) for its bounded format.

The [native collection bridge](../../crates/aac-http/src/collection.rs) sends
`failover-inventory` to the pinned agent over existing SSH aliases. The agent reads
its own supported sign-ins and returns normalized usage plus nonsecret identity and
revision metadata; it verifies them again after collection. Successful observations
persist under private `account-usage-failover/` storage with their original sample
times. Temporary source failures can therefore display cached usage after restart.
Identity changes invalidate the associated reading, and fallback never changes
which account a program uses. Primary sign-in warnings remain visible alongside
fallback usage. Obsolete observation files are pruned to 256 recognized private records.

A provider's HTTP 429 applies one persisted identity cooldown across source
aliases and computers, including native Codex and Antigravity collectors,
honoring the bounded `Retry-After` value. Alternate hosts are not queried for
quota during the cooldown. Muse's healthy cached reading retains its existing
300-second refresh budget without requesting another inference key or a peer
refresh. Explicit account sources,
registry bindings and lifecycle ownership remain unchanged.

Private `~/.ccs/account-usage-sources.json` (or the selected CCS home) uses a
version-1 manifest with a `sources` array. Each entry names one retained provider,
its `ubuntu`, `mac` or `windows` platform, and optionally an already approved
`sshHost` alias. The service validates a bounded manifest, rejects duplicate or
unsupported provider entries, and does not accept arbitrary commands or paths.
Without a manifest the additional-provider sources default to local Ubuntu;
absence of a local valid login is reported as unavailable. Consult the
source parser
before changing an existing deployment.

Nas1, the fourth computer, is a second Ubuntu computer and needs no new
`platform` value. A source runs on Nas1 when it is saved as `platform: "ubuntu"` with
`sshHost: "nas1-agent"`; the pinned native agent runs over SSH, and the dashboard
derives the display host from that pair. The persisted
platform stays `ubuntu`, so the version-1 manifest, registry v2, quota history
and every earlier package read and collect such a source unchanged. A quota
reading belongs to a provider account, not to a computer. Nas1 can supply a
verified fallback reading without moving the primary source or adding a duplicate
account row. Each provider still needs its supported sign-in or capsule there;
the service does not infer credentials from usage logs. Lifecycle that writes to a
computer (add, sign in again, replace key) is not offered for Nas1: AAC stores no
keys or managed sign-in state there, and the key store refuses an Ubuntu source that
has an `sshHost`. Remove only stops the dashboard reading a source saved for
Nas1 and says so ("Its sign-in on Nas1 is not changed."); it runs nothing there.

Registry v2, the private `account-usage-accounts.json` (0600, at most 64 KB),
lists several accounts per additional provider (at most 16 each, 64 in all).
When it exists and is valid it is the only source; when it exists but is unsafe
or malformed, every additional provider reads "Account list could not be read
safely" and the version 1 defaults are not used; when it is absent the version 1
manifest is read exactly as before. The dashboard never writes version 1: the
first lifecycle write copies the effective version 1 sources into v2 as
`discover` entries with ids `<provider>:usage`, so an older package that only
reads version 1 keeps working. Each account has its own source-bound observation
cache; provider rate limits are shared by verified identity. The packaged usage
bundle selects `discover`, key, capsule, config-home or Antigravity profile
credentials through bounded identifiers, never caller-supplied credential paths
or secrets. The dashboard's trusted Claude Desktop profile configuration is
forwarded privately to its Windows host so existing custom paths do not require
a second manifest on that computer. Direct legacy collectors retain their existing arguments and helper
compatibility checks. See the registry.

The display-only visibility file `account-visibility.json` (0600) holds two
independent pairs of lists: `hiddenProviders` and `hiddenAccountIds` for the
dashboard, `trayHiddenProviders` and `trayHiddenAccountIds` for the Mac and
Windows trays. Changing one pair never changes the other, so an account can be
shown in both, hidden only from the dashboard, hidden only from the trays, or
hidden from both. Hidden accounts are still collected; the dashboard marks each row `hidden` (dashboard) and `trayHidden`
(trays) and lists every provider in `providers[]` with `visible` and
`trayVisible`. The dashboard follows only `visible` and `hidden`; the trays
follow only `trayVisible` and `trayHidden`. An unreadable file is never treated as
empty: the dashboard keeps the last good lists, sets `settings.visibilityAvailable`
to false, and shows nothing hidden only when it has never read the file. Every
private store refuses a folder that others can write.

API keys added from the dashboard (Kimi Code, Z.ai, OpenCode Go, Mistral Vibe, Nexus) are kept by the
[native key store](../../crates/aac-agent/src/key_store.rs) in
`account-usage/keys/<provider>-<keyId>.json` (0600 in a 0700 folder) on the host that
collects them; another host is written through the pinned agent's `key-store` verb
with the key on stdin only. The API returns only the last four characters and a
fingerprint. A new key is checked once by the collector: a rejected key is deleted
again, a network failure keeps it as unverified. Codex accounts are added or signed
in again with `codex login --device-auth` in a private staging folder, never in the
native `~/.codex`; the identity must be new (Add) or unchanged (Sign in again, which
uses the workspace and person rules of `codex-activation-identity.ts` and a fresh read
of the live login), and the active, default and last profiles cannot be removed. Key
files that no account names are swept after an hour. Claude profile creation and
removal into a 30-day trash are implemented against a host transport but stay off
until the Windows launcher and the usage helper read profile ids from the inventory;
`CCS_CLAUDE_HOST_LIFECYCLE=on` in the server's environment turns them on for that
process only (a supervised dry run, or a sandbox with fake hosts). A computer's
default Claude profile (a launcher marked `isDefault`, or one whose data folder is the
app's own `Claude` folder, in any case) is never removed from the dashboard: Remove
answers 409 `account_protected` whether the host steps are on or off.

Claude desktop launch mappings remain in `claude-desktop-profiles.json`, using
the existing profile IDs. Qwen Token Plan and Muse Code portal quota use the
dashboard's write-only **Paste session** flow. Each OpenCode Go account's Zen
prepaid wallet is pasted per account from that account's own row and rides
inside the account's card as its wallet balance line; there is no separate
wallet card. The verified cookie header is stored by `aac-files` with
owner-only permissions and read directly over HTTPS by Rust; no browser
extension or native-messaging host participates. Expired or missing Qwen and
Muse sessions report `needs_sign_in` and retain only an already verified cached
reading. An OpenCode Go key without a wallet session has no wallet line; a
failed wallet read keeps the cached balance or shows an unavailable line, and a
workspace that cannot be matched to the account shows nothing (logged).
Native companions store dashboard connections as described in the
[Mac](../../macos-bar/README.md) and [Windows](../../windows-bar/README.md) guides.

Displayed accounts preserve provider identity, source/platform provenance,
genuine zero, unknown values, signed balances, overages, every applicable quota
window and separate reset/expiration. Cached samples retain their original
sample times. Muse keeps a prior reading only for explicitly classified temporary
rate limits, provider failures or network failures with the same verified
identity and source. Hard, unknown or unclassified failures clear that reading;
later retries cannot restore it. Identity changes cannot inherit another
account's cache.

Muse refresh/backoff and Qwen/OpenCode projections are tested offline in their
Rust reader and collector source roots. A fixture proves parser/guard behavior,
not live availability. [Analytics](index.md) uses observed snapshots without
invented points; local Ubuntu Claude/Codex token totals cannot be assigned to the
current active account or treated as subscription charges.

Old API profile routing, proxy rotation and managed web-search/image tools belong
to upstream history. The current dashboard and Docker entrypoint do not start
those runtime services.
