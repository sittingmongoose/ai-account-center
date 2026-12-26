# AI Account Center Codex Account Contract

The retained CLI surface is `ai-account-center codex-auth import-default <name>`;
add, sign in again, list and remove live on the dashboard's Accounts page
(`--help` prints the current options).
`ccs codex-auth` remains compatible; `ccsx` and the other retired runtime bins
only give migration guidance. The former shell-export/use/switch/runtime-launch
flows and `activate` are retired: AI Account Center reads each saved login's usage
and no longer switches the shared login ([retirement note](activate-in-place.md)).

## Existing credentials and storage

Import preserves the native `~/.codex/auth.json` source. Profile credentials
remain in private `~/.ccs/codex-instances/<name>/` with the existing registry,
shared-resource links/fallbacks and private atomic-write/backup behavior.
Preserve profile-local content, native sessions and shared config/resources.

The profile resource helper,
configuration link helper and
plugin-cache helper own those
compatibility boundaries. Existing profile names, session aliases and home
overrides are not renamed with the product.

Removing a saved login shares the Codex login lock and rechecks the native login
before changing profile files. Every saved alias matching the current native
account stays protected, including with `--yes` or `--force`. Unreadable native
authentication or an unverifiable saved
identity also keeps the profile while a native login exists. `--force` only
overrides the saved-default selection. Confirmation, backup and rollback remain
part of removal.

## Idle saved-login renewal

The server renews idle saved logins itself. About four days before a saved
login's access token expires (the token lasts 10 days), AAC refreshes it with
OpenAI. The check runs three to five minutes after the server starts, then every
six hours, plus or minus 30 minutes. A busy sign-in or removal makes the check
retry shortly.

AAC leaves these logins alone: the login Codex is using (Codex renews it itself),
a login that a running Codex app uses directly, and a login that another Codex
home on this machine shares (the same refresh token, session id or sign-in time).
Renewing one copy would sign the other out, so Sign in again on one of the copies
to separate them. Renewal shares the Codex login lock and never waits for it.
Renewed tokens are written atomically, only back into the same profile folder.

The dashboard and `GET /api/codex/profiles/quotas` report a login that OpenAI
rejected as needing Sign in again, and Sign in again restores it. Set `CCS_CODEX_RENEWAL=0` to turn renewal
off; a rejected login still shows Sign in again.

Usage requests keep their timeout through response-body reads. A stalled body
times out and retries once, so later refreshes can retrieve a new reading rather
than staying attached to a stuck request. Temporary failures retain the last
successful reading as cached and do not change saved credentials. Banked resets
are totaled across all expiration groups for that account; Details retains each
group's own expiration. Reading usage never redeems a reset.

## The live login

The account in the shared `~/.codex/auth.json` is shown as **Active on Ubuntu**.
It is a fact the dashboard reads; AI Account Center never moves it to another
account. Sign in again on the live profile renews both the saved profile and
`~/.codex/auth.json` with the same account, both or neither; a sign-in to a
different account is refused (`identity_mismatch`), and Remove still refuses the
live profile (`account_active`). Restart a Codex app that is open on Ubuntu so it
reads the renewed login.

## Central Logins step 3: T3 logins only

Step 3 retires AAC's saved Codex copies without deleting them. On the dashboard
computer, `aac-agent --logins-quarantine --codex --claude-renewal-host <name>`
records each saved profile's account identity (a digest of the workspace and
person binding, never a token) in `logins-step3.json`, then moves every
`codex-instances/<name>/auth.json` into `disabled-rollback/` (0700, neutral file
names, so no reader or refresher finds it). From then on each Codex row is read
only through a login a tool owns on that computer, a T3 instance's own home or
`~/.codex`, whose identity is the recorded one. A login of another account is
never used, and neither is a saved copy or the local session files. A profile
with no such login shows **unavailable** with the reason. Each of those logins is
kept alive by its own round, apart from reading: two minutes after the server
starts and then every six hours it takes each Linux usage computer in turn, the
first one included, and on that computer asks Codex, through that computer's own
agent, to renew every login of a pinned account that a tool owns, one after
another, each with its own lock, backoff and clock. A computer that is off is
skipped without a row and tried again in the next round. A login with less than
three days of access token left is due.

The inventory each agent answers carries a `logins` list beside `candidates`,
one entry per login file (two paths to one file are one entry): its locator, the
identity key, when the access token ends, and whether there is a refresh token.
It holds no path, no secret and no email. The round and the reading path both ask
that list, so an agent too old to answer it leaves nothing due and nothing asked.
The agent orders that list, because it alone knows T3's settings, in four
groups, each by lowest locator: first the login home of an instance in the
settings (its `shadowHomePath` when set, else its `homePath`); then `~/.codex`
itself when an instance in the settings writes there, which it does when it names
`~/.codex` as its own `homePath` with no shadow home and when it names neither
path; then a folder under `~/.codex-t3`, or a T3 `shadow` folder, that no
instance in the settings uses, such as a leftover copy; then the rest, a
`homePath` shared beside a shadow home among them. `~/.codex` is never in the
first group. These four groups are the Codex reading's own: Claude's reading
keeps `~/.claude` first and the instance folders after it, whether or not an
instance writes `~/.claude`. Reading, reset claims, renewal and sign-in take the
first entry of the pinned identity, so they always mean the same login. Sign-in
puts a signed-out instance named for the account before a login of the last two
groups. For an agent too old to send the list, the reading takes the lowest
locator.

A computer can hold two homes of one account, and AAC reads only the first of
them. The inventory also answers, per home, which accounts it may serve and
whether one of them needs a sign-in there - `~/.codex` itself always listed
beside the instances' homes, whether or not an instance names it. A home is
offered to the account AAC last saw signed in there: the reading writes that down
in one private file per computer (`codex-homes.json` beside the renewal state, in
`~/.ccs`, whatever data folder that reading was given). The first computer that
answers is read once a minute; the others are read when the first lacks the
account, and by the renewal round, two minutes after the start and then every six
hours. Until one of those reads it, AAC can still name the earlier account there,
and what comes and goes between two readings, or while the dashboard is off, is
never seen. An instance's name is no evidence for an offer;
it is only what the button says. A home holding a login of the asked account that
has ended and that Codex can no longer renew is offered by that login's own
identity. Either way an instance has to write there now, and the home must hold no
login AAC may not touch.
The row then says so under the account's label, "The terminal's Codex on
<computer> is signed out" or "T3's Codex on <computer> is signed out", with a
button to sign in at that home alone; a home the row was read from is never
offered, and a home no account claims is not shown; a kept reading keeps the home
its row offered. The agent refuses a home that another account owns, or one that
stops needing a sign-in before the click, and nothing is written.

A home whose `auth.json` does not parse is not a reason to refuse the computer's
reading while another home answers: it is left out of the list and named in
`incompleteSelectors`, so the other homes still answer, and that home can be
signed in at. A home that holds tokens without an account, or a folder where the
login file belongs, is left out too, but AAC never writes over it and does not
offer it: Codex may still be using that login. A file that does not parse also
stops renewal and reset claims on that computer, as it always has, because half a
file may hold the login being renewed; tokens without an account only keep those
two away from that one home. A reading that could not be made at all is `failed`;
a computer whose only home is one of the two above is not, because that home is
named. Which of them it is decides what the home still allows: a home whose file
does not parse can be signed in at, in place of the login it cannot read, while a
home that holds tokens without an account cannot, and nothing is written over it.

A reading asks for a renewal in the same pass when OpenAI refuses the login or its
access token has ended. The request says why (`refused`), so Codex renews although
days are left; the file, the backoff and an earlier refusal still count. After a
renewal AAC takes that computer's inventory again and reads with the new row,
because a renewed login is a new revision.

A sign-in that never reaches its install leaves its staged home behind on that
computer. The next reading pass there clears it once it is half an hour old; a
sign-in session ends after fifteen minutes, so one still running is never cleared.

Codex's own clocks bound the work: 20 seconds to start, then 50 seconds for the
token request. Those two numbers give the verb's whole limit and the dashboard's
deadline (70 seconds plus 5 for the answer), and the caller's deadline still ends
everything.

A row shows **needs sign-in** only when Codex calls the login ended: it answers
with an auth method and no token, and a further read of the file shows it
unchanged. Every other answer (busy, waiting, no answer, a missing `codex`
program, a transport failure, an agent too old) is a failed reading: the last
good reading stays shown and is not forgotten. After a refusal-driven renewal AAC
remembers the login it produced; when OpenAI refuses that same login again it is
not renewed again until the file changes or 24 hours pass, and the row says so
plainly. A login whose refresh token another home on the same computer also holds
is not renewed at all (the answer is `shared`), the same rule that protects saved
logins above: spending it would sign the other copy out. The row says so: that two
folders on that computer hold one login, and that Sign in again separates them by
giving that home its own login. AAC never contacts the
token service itself and never writes a login; Codex does, with its own file and
its own lock.

To add a new Codex account while step 3 is active, sign in to the account in a
T3 Codex instance first, then either use **Add account** under Codex in the
dashboard (which discovers unpinned T3 Codex logins and pins the selected
identity into `codex-profiles.yaml` and `logins-step3.json`) or run
`aac-agent --logins-pin-codex <profile-name> [--email <email>] [--data-root <path>] [--dry-run]`.

Usage reads try the primary T3 Codex host first. When it has no login for the
account, cannot be listed, or its read fails, the same account's own T3 login is
read on the other Linux computers in configured order; a login that needs sign-in
on the primary host is shown as such and not replaced. When no computer answers,
the row shows the last successful reading as **cached** with its real time; a
login that is missing everywhere or a plan the provider refused stays
unavailable. Step-3 candidate discovery queries the primary T3 Codex host first
and refuses with `502 inventory_failed` when the primary host fails or returns an
incomplete inventory, rather than presenting fallback hosts alone as a complete
list. If a fallback computer cannot answer or returns an incomplete list, **Add
account** names the computers it could not check. When a pin or remove rollback
fails, the dashboard names the state the files were left in. Dashboard pinning is allowed over any authenticated dashboard
session (without requiring the trusted-transport gate used by legacy Codex Add)
because the browser submits only a profile name and an identity digest, never a
token or sign-in code, while session, origin, and CSRF admission still run. Both
the dashboard and CLI refuse profile names that still exist under
`codex-instances/` or in `disabled-rollback/manifest.json` so a later
`--logins-restore` cannot revive an earlier account under a reused name. If a hand edit or storage failure ever leaves a pin in `logins-step3.json`
without a matching row in `codex-profiles.yaml`, the dashboard lists that
pin-only entry as an unavailable Codex row with **Remove** enabled (which
removes only the pin from `logins-step3.json`), and **Add account** surfaces
its T3 sign-in with the pinned profile name filled in and locked for repair.
`aac-agent --logins-pin-codex <profile-name>` repairs under that pinned name
and names the pinned profile in its refusal if a different name is passed. If
`aac-agent --logins-restore` fails with `Busy` because a dashboard pin held
`logins-step3.json`, running `--logins-restore` again is safe and completes the
restore.

The same switch cuts Claude renewal to that computer's sign-ins, one per
account. The name must be a computer in the Claude renewal settings, or the
command refuses (a wrong name would pause renewal everywhere). The dry run and
the switch-on list the profiles that stay renewed there and every second
profile of an account, which is not renewed; switch-on is refused until each
such profile runs on a static token or is listed with `--claude` in the same
run (only on the renewal computer itself). On every other computer,
`aac-agent --logins-quarantine --claude <profiles>` moves the Claude sign-in
files of profiles that already run on a static `claude setup-token` token. A
profile is refused, and named, unless that computer holds a delivered Claude
token for its account that reads cleanly, and, where the static logins
registry lives, the registry shows it delivered there with one clean read. The
account is `claude:<profile>` or the Claude account signed in with the same
email; name it as `<profile>=<account>` when neither fits (such as
`default=work`). `aac-agent --logins-status` shows what is
held, and `aac-agent --logins-restore` (the exact command is printed by the
quarantine) puts every file back, never over a newer one, and turns the switch
off. A purge of `disabled-rollback/` is a separate, later action.

The retained account tests, dashboard service and native clients own validation.
Use offline fixtures and isolated private paths; signing in or live provider
requests are separately authorized actions.
