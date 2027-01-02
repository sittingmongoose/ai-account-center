# AI Account Center user guide

The detailed reference behind the [README](../README.md): every page, control, sign-in flow,
security setting and operating note, kept in one place. The README has the overview and
quick start; come here when you need the exact behavior.

AI Account Center runs its dashboard on a Linux computer and can reach remote computers over
SSH: a Mac and a Windows computer (Claude desktop profiles, collectors, Analytics, app updates
and the native trays), and optionally a second Linux computer used only for Update apps,
Analytics and verified usage fallback. The remote computers and their SSH aliases are fixed
in source, not set in Settings ([system architecture](system-architecture/index.md)).

## Dashboard pages

The dashboard serves five pages (`/`, `/analytics`, `/accounts`, `/status`,
`/scoreboard`) with a sign-in page when its own login is configured.

- **Home** shows Claude, then Codex and Antigravity (the live login on Ubuntu marked Active),
  then one card per account of the other providers (Cursor, Muse Code,
  Kimi Code, Qwen, Z.ai, OpenCode Go, Mistral Vibe, Nexus). Meters show provider-reported
  percentages with severity colours and reported overage. A missing reading is drawn as unavailable, never as zero.
  Fable appears only for Claude Max plans, from the `seven_day_fable` window.
  A window whose reset time has passed while its reading predates the reset
  reads "Reset at 10:15 AM · new reading pending" over a dashed track until a
  newer reading arrives. Clicking a row opens Details with every visible quota
  window, balance, reset and expiration. **Use reset** in Details spends one of the
  account's banked resets after a confirmation: Claude, Codex, and Antigravity
  accounts signed in through AI Account Center. If no clear answer comes back, Details says so and
  offers **Check again** instead of another reset until a fresh reading settles it
  ([how it works](reset-claims.md)).
- **Analytics** keeps the Usage page: range presets (24H, 7D, 30D, Month, All)
  and custom ranges, a provider picker, KPI cards, tokens by provider, the
  usage-trends chart, cost by model, the model donut, sessions, token
  breakdown, cache efficiency, a weekday x hour heatmap, daily cost by
  provider, quota history and the resets agenda, all in local time. CLI logs
  on every computer provide token and activity charts with API-equivalent cost
  estimates; those estimates are not subscription charges or billing
  attribution.
- **Providers in Analytics.** Usage counts under the dashboard provider whose
  subscription or route served it, not under the tool that logged it. Claude
  Code, Codex, the Muse Code CLI and Antigravity are their own provider's
  usage. OMP and zcode log a route per call (for example a Z.ai coding plan or
  Kimi Code), so their usage counts under that route's provider (Claude, Codex,
  Antigravity, Muse Code, Cursor, Kimi Code, Qwen, Z.ai, OpenCode Go, Mistral Vibe or Nexus). A
  route no provider claims (a local model server, OpenRouter) counts as
  "Other", never a guess. The provider picker lists every provider with usage
  in the range; picking one shows its usage by model, and the session rows and
  daily cost chart follow the same split.
- **Included usage** in the Analytics header lists every CLI log source behind
  the Usage totals and each source's state and last scan, per computer.
  Sources are tools on a computer (for example Claude Code, Codex, OMP, Muse
  Code, zcode or Antigravity); they are not providers. Cost with no logged
  amount and no listed rate reads "Not logged", never $0.00, and totals that
  leave it out say "partial". Settings can add extra usage-log roots per
  computer.
- **Accounts & Settings** lists every provider with its accounts: status,
  last sample, how it signs in, and fixed action slots. Claude Open on Mac or
  Windows, the usage-refresh interval and the appearance are live, and so is every sign-in and sign-out control the server offers. The
  settings column holds the Dashboard sign-in block, Update apps results by
  computer, read-only connection facts and About (the version and the
  credits).
- **Status** shows task progress, open questions, threads, computers, browsers
  and recordings, and account usage, read from the agent reports on the
  dashboard host ([Status tab](status-tab.md)).
- **Scoreboard** says which models to use for which work from planned
  benchmarks and observed agent work, labelled apart, with sample sizes and
  evidence ([Scoreboard](scoreboard.md)).

## Hologram view

The **Hologram** button in the header of Home and Analytics opens the same readings as 3D scenes.
Each chart stands in one of eight landscapes: a city in the rain, a container port, a lighthouse
coast, a volcanic cove, Kyoto, a prairie with a tornado, a canyon and a snowy mountain. On both pages
the first eight charts show all eight, and the other charts follow in turn. Home adds the usage charts of
Analytics to its own, and reads their numbers only while its scenes are open. The view needs a
browser with WebGL 2, and none of its files load before the first opening. That opening downloads about
5 MB for the scenes. The browser then fetches the music and the face detector in the background, about
28 MB more, and keeps everything, so the view and its sound also work without a connection. An update
downloads only the files that changed. So that the charts open offline too, Analytics reads its page once
more with their numbers after five quiet seconds, unless the browser holds such numbers for the same range
and provider from the last day. With the browser's data saver on, neither happens in the background: it
fetches only what you use. Offline, a scene may only have the numbers of another provider choice; its status
line then names that choice, such as **data for All providers**.

- **Charts and readings.** Swipe up or down for another chart and tap an object for its reading, or
  use the arrow buttons. Every scene writes **Cached** before a reading saved earlier and **Partial**
  before an incomplete one. The card at the bottom shows the chart and the selected reading: tap its
  title for the list of all charts, or the reading for the list of all accounts. Close-up moves to the
  selected object.
- **More** holds the tour, the opening, the reading in front, its details and the style, on a usage
  chart also the filters. Full page leads to the normal page, and Return to 3D in the header leads back.
  From a usage chart on Home it closes the scenes and opens Analytics.
- **Style** has four looks for the same scene: Cinematic with real light and real materials, Sculpted as
  a matte clay model, Mechanical in steel and brass, Holographic in glowing blue lines. The grid below
  them draws lines or dots that make depth easier to see.
- **Looking around.** Flick sideways to spin the scene. Hold, then drag to look around it.
- **Head tracking.** Track follows your head with the front camera, or with the webcam of a computer,
  so the scene keeps its place behind the glass while you move. It needs HTTPS or localhost, and your
  permission. The pictures stay on the device. On a computer, first enter the width of the view and
  your distance to it under Settings > Fine tuning > Webcam on a flat screen. A computer that finds your
  face too late or too rarely leaves the view still and says that tracking is too slow.
- **Sound** starts muted. Settings > Sound has separate switches for music, surroundings and touch
  sounds.
- **Animation.** Under Settings, Always keeps rain, boats and lights moving, At the start plays only the
  opening and Off stops them. A device set to reduce motion shows still scenes. After four and a half
  hours in the same scene the picture goes out of focus for a second and the scene begins anew.
- **iPhone Duo.** On the half-folded display the scene stands across both halves and bends with the
  hinge. If the camera loses your face, a line says which way to tilt the upper half. Settings >
  Calibration rings shows whether the depth lines up with your eyes; its bar has the camera, a slider
  for the view from each side and, under More, the eyes, the sides and the grid. Fine tuning has every
  measurement, with one button back to the recommended values.

## Visibility switches

Each provider and each account has two independent switches on
Accounts & Settings, both saved on the server: **Show on dashboard** and
**Show in tray**. The dashboard follows only `providers[].visible` and
`accounts[].hidden`; the trays follow only `providers[].trayVisible` and
`accounts[].trayHidden`. Each account can therefore be shown in both, on one
only, or in neither. The two lists are stored as four independent lists, so a
dashboard switch never changes a tray list and the reverse holds. Hidden
accounts are still collected.

## Account add, sign-in again and remove

What a control may do comes from the server. A control is live, off with its
reason in plain words, refused (the click opens the reason and sends nothing),
or marked "coming" where the server has no flow or route yet.

| Provider | Add | Sign in again | Remove |
| --- | --- | --- | --- |
| Claude | A profile on Mac and Windows, then guided sign-in in the provider app | Guided app sign-in; Open on Mac or Windows from the row | To the 30-day trash, with Restore; a computer's default Claude profile is never offered for removal |
| Codex | Device code on Ubuntu, with the page, code and Cancel | Device code again; the identity must be unchanged. On the live login, `~/.codex` is renewed too | With confirmation; the active, default and last profiles cannot be removed |
| Antigravity | Google sign-in from the page (below) | The same sign-in, on the computer that keeps that row's login; the identity must be unchanged. A live Antigravity login of the account there is renewed too | Deletes the saved login; no trash; the live login cannot be removed |
| Cursor | Guided app sign-in (one account) | Guided app sign-in, Open on Mac | With confirmation |
| Muse Code | Re-check is live; sign-in reads "coming" | Re-check | With confirmation |
| Kimi Code, Z.ai, OpenCode Go, Mistral Vibe, Nexus | API key in a masked field; only its last 4 are shown afterwards | Replace key | Deletes the stored key |
| Qwen | Guided browser-extension sign-in on Windows | Guided sign-in, Re-check | With confirmation |

Antigravity's **Sign in again** and **Add** start `agy login --no-browser` on
the computer that keeps the login: the one the row names when its numbers come
from there, otherwise the Linux `ubuntu` computer, which can be the dashboard
itself. AAC reads that computer's own `agy` login too, and T3's login, a saved
copy and `agy`'s own login are one account, never three: an account appears only
after Google says which account a login belongs to, and a login Google cannot
place is shown as that instead of guessed. What AAC reads on that computer is
what the row's numbers show. The login `agy` itself holds keeps the row that the
Antigravity account for that computer gives it; every further account the
listing shows that no saved copy holds gets a row of its own, with the address
Google confirmed, the computer and the numbers. An account a saved copy already
holds never gets a second row, and when the program cannot read what a saved
copy holds, the accounts it might hold are left out rather than guessed. Such a
row has no Sign in again, no Remove and no name of its own: **Add** on the page
saves the account here, and from then on its saved row is the one to manage. The
dashboard keeps an Antigravity entry for each computer in its own list of
accounts; when that list has no entry for the computer and no copy stands beside
it, the row stays and says a sign-in is missing, so nothing else on the page
takes that computer away. Removing that entry is the one thing that does: every
Antigravity account found on that computer that no saved copy holds leaves the
page, and no sign-in is changed. Those rows come back only when Antigravity is
set up again for that computer.

A login that `agy` reports as signed out, that Google refuses outright, or that
Google says belongs to another account, is asked about again only after ten
minutes or once its file has changed, so a dead login does not hold up the
numbers of that computer. A login Google could not answer at all, because `agy`
stopped responding, because Google could not be reached, or because something
else went wrong, is asked about again on the next read, and that read can take
up to 9 seconds. Clicking **Sign in again** while an earlier sign-in is still
being cleaned up is accepted and waits behind that clean-up; the waiting one can
be cancelled before it starts anything. While a sign-in is clearly running, a
second one of the same account is refused. A record left by a crash cannot be
told apart from a live one; it blocks nothing, so a second sign-in of the same
account may start beside it, and the record says so. The panel shows Google's
sign-in page and you paste back the code Google gives you. The sign-in waits in
a private temporary folder and is put in place only after Google confirms which
account it is. **Sign in again** refuses another account and changes nothing.
For the same account it replaces the login the row reads on that computer (T3's
own first, then a saved copy), and the computer's own `agy` login when that is
the same account; the dashboard then saves its own copy. When the row reads a
login that belongs to another tool on that computer, the panel says that tool
keeps its old login until you sign in there. **Add** saves the account as a new
profile. That computer needs `agy` and a current AAC agent, and the page says so
when either is missing or the computer cannot be reached.

Cancel stops a Codex, Muse or Antigravity sign-in until it changes a login.
From then on the sign-in finishes and reports what really happened, also when its
15 minutes run out.

Without a trusted connection, or with no Linux `ubuntu` computer configured,
both answer with the terminal command on Ubuntu, which the dashboard shows
verbatim:

```bash
ai-account-center antigravity signin <profile>
```

Claude add, remove and restore need the server's Claude host steps
(`CCS_CLAUDE_HOST_LIFECYCLE=on` for that server process). They are off by
default, so those controls read "coming" until you turn them on. The default-profile
refusal (409 `account_protected`) holds either way. A just-added pending
Claude profile cannot be opened from its row; open "Claude (\<id\>)" from
Applications or the Start menu.

None of these controls, and no account switching, activation, key storage,
sign-in or Claude desktop flow, targets the optional second Linux computer: it
holds no AI Account Center account state.

## Claude Code sign-ins that renew themselves

Every Claude Code sign-in ends about 30 days after it was made, and refreshing it does not move that
end. The server's Rust renewal job runs every 10 minutes, reads every sign-in on every computer,
renews each one about a day before it ends (after an unsolved CAPTCHA it waits 12 hours and asks you
once instead of retrying) through a Chrome profile kept signed in to claude.ai for that account,
and checks the renewal again 9 hours later.

- **Home:** each Claude row says "Auto-renews · next end Nov 29", or what needs attention ("Sign-in
  renewal needs you", "Signed out on Windows", "Sign-in renewal stopped" when the runner has not
  reported for an hour). The Claude header adds "1 sign-in step needs you" in the warning colour.
- **Details:** what to do (for example "Solve the CAPTCHA in the Chrome window for ... on the Mac"),
  who renews, when the account's claude.ai browser session ends, and one line per computer and
  profile: its end, its last renewal and when the next one starts.
- **Notice:** each new step only a person can do raises one notice. The runner also brings the
  Chrome window forward and posts a desktop notification on the Mac; agents see the same line at
  the top of `aac-usage`.

A person is needed only for a CAPTCHA: when an account's claude.ai browser session has ended (about
every 28 days) or when Cloudflare puts its "Verify you are human" check in front of claude.ai. After
one is passed the runner carries on by itself and signs in the other accounts whose sessions end
soon, so those come in the same sitting.

## Dashboard sign-in, devices and pairing

The dashboard has its own username and password login for browsers, separate
from provider logins. The sign-in page shows tries left after a wrong
password, a countdown while paused, and whether the session ended or was
signed out from another browser.

- **Password change** (Settings > Dashboard sign-in) needs a secure
  transport. It offers "Also sign out other browsers" (on by default) and
  names the paired trays that stay signed in; a password change never signs
  out a paired tray.
- **Devices.** Each tray pairs once with the dashboard password and then uses
  its own revocable device key. The dashboard lists paired trays with Revoke,
  plus Sign out other browsers and Sign out all devices. Keys rotate after
  30 days and expire after 90 days unused.
- **Signed-in browsers.** At most 500 browsers can be signed in. When one more
  signs in, one is signed out: first any whose sign-in has already ended, then
  the one unused longest that did not ask to be remembered, then the one unused
  longest that did. A browser with the dashboard open right now is signed out
  only if all 500 have it open. The browser that is signing in always gets its
  place.
- **When sign-ins cannot be checked.** If the dashboard cannot read the file that
  holds the session epoch (`~/.ccs/auth/state.json`) this once, it does not call
  the browser signed out: the page keeps what the browser saved and shows the
  sign-in form with one line saying the check could not be made, and signing in
  repairs the file. Sign-out, "sign out other browsers" and the page's live
  connection wait with an "unavailable, try again" answer meanwhile; a request
  writes no record, though loading the page still counts as a use and rewrites
  this browser's own. A file that is damaged rather than unread — its contents,
  version, owner or mode — is repaired at once on the next request, and every
  browser older than it is signed out in the ordinary way; a file the dashboard
  may not read is not damaged and is only repaired by a sign-in. A sign-in with
  the right password repairs what nobody could read, and the dashboard starts even
  when it cannot read that file at start; that is a repair, so it signs the other
  browsers out. It cannot repair a folder that a sign-in may not read or write, or
  something that is not a file standing in the place: put that right first.
- **"Trust this local network"** (Settings > Dashboard sign-in) is off by
  default. When it is on, plain HTTP from a peer in the trusted networks
  counts as secure for password change, LAN first-run setup, device pair and
  rotate, key add and replace, sign-in job create and auth-code submit. A
  signed-in session from a trusted peer on a private LAN address may also save
  Settings, preferences and account visibility, remove accounts, claim resets
  and delete saved sessions over plain HTTP (a plain hop from a peer outside the
  trusted networks never may, and a public or CGNAT range in
  `trusted_networks` never counts for these writes, whatever it holds). The
  default trusted networks are 10/8, 172.16/12, 192.168/16 and fc00::/7;
  `dashboard_network.trusted_networks` in config.yaml is a CIDR list that
  replaces them. Turning trust on is allowed only from the dashboard computer
  itself (loopback) or by editing the config file; turning it off is allowed
  from any signed-in browser. The page shows "This connection: \<peer\>,
  trusted local network", "not trusted", "this computer" on loopback,
  "\<peer\>, encrypted" over direct HTTPS, or "\<client\>, encrypted
  through the HTTPS proxy" behind the HTTPS reverse proxy below.
- **Plain HTTP and WireGuard.** The dashboard stays on plain HTTP at its LAN
  address; there is no HTTPS. The risk, stated plainly: when trust is on,
  passwords, keys and sign-in codes cross the home network without
  encryption. It works over a WireGuard VPN when its clients arrive from a
  private range (for example the router's 10.6.0.x client subnet) or
  translated to the router's private address; an unusual VPN subnet can be
  added to `trusted_networks`. Public, link-local, CGNAT and unknown peers
  stay refused unless listed, and proxy headers never carry trust (except
  from the HTTPS reverse proxy below, and even then never LAN trust).
- **HTTPS reverse proxy on another computer.** To reach the dashboard from
  the internet without a VPN, put an HTTPS reverse proxy (for example SWAG
  on a NAS, behind Cloudflare) in front of it and tell the dashboard the
  proxy's exact LAN address, on the dashboard computer:

  ```sh
  ai-account-center dashboard proxy set --address 192.168.1.20 --origin https://aac.example.test
  ai-account-center dashboard proxy status
  ai-account-center dashboard proxy off
  ```

  `set` checks the values, saves the previous config.yaml next to it as
  `config.yaml.bak-proxy-<UTC time>` (0600) and writes `dashboard_tls`
  (`trusted_proxy: lan-https-proxy`, `trusted_proxy_addresses`,
  `public_origin`). The running dashboard applies it to its next request;
  no restart is needed. The address must be one exact private LAN address
  (up to 8, repeat `--address`): `set` refuses a range, loopback,
  `0.0.0.0`/`::`, a public address or one of the dashboard computer's own
  addresses, and if config.yaml holds one anyway the proxy stays off (fail
  closed, with one log line) while the usage hub keeps answering on
  loopback.

  What the dashboard then does with requests from that address:

  - They count as secure only with `X-Forwarded-Proto: https` and a valid IP
    address as the last `X-Forwarded-For` entry, which is taken as the
    client. Entries further left are ignored. They are never LAN-trusted and
    never count as the dashboard computer, and a password is taken only
    over their HTTPS side.
  - Their sign-in limits use their own keys (`proxy:<client>`), so nothing
    on the proxy's computer can spend the budget of the browser on the
    dashboard computer or of a LAN computer, whatever `X-Forwarded-For` it
    sends. All forwarded sign-ins also share 30 refusals per hour; anyone on
    the internet can use those up, but LAN and loopback sign-in never
    depend on them.
  - A browser session or tray key that ever crossed the LAN over plain HTTP
    does not work through the proxy: sign in again there. LAN and tray use
    over plain HTTP work as before.
  - `/v0/management` (the T3 usage hub) answers 404, and anonymous visitors
    are not shown the local network or session settings.

  A SWAG server block for this, with placeholders (`aac.example.test` for
  the public name, `192.168.1.10` for the dashboard computer). It accepts
  only Cloudflare, takes the client from `CF-Connecting-IP`, overwrites
  `X-Forwarded-For` with that one address, sends security headers on every
  answer and blocks the usage hub. It does not include `proxy.conf`, which
  would send a second `Host` header and make every change fail with 403.

  ```nginx
  # The TCP peer must be Cloudflare. $realip_remote_addr is the peer before
  # the real client is restored (allow/deny would see the client instead).
  # One line per range in https://www.cloudflare.com/ips-v4 and /ips-v6.
  geo $realip_remote_addr $aac_peer_is_cloudflare {
      default 0;
      198.51.100.0/24 1;                # placeholder: each Cloudflare range
  }

  server {
      listen 443 ssl;
      listen [::]:443 ssl;
      server_name aac.example.test;
      include /config/nginx/ssl.conf;
      client_max_body_size 4m;

      if ($aac_peer_is_cloudflare = 0) { return 444; }
      set_real_ip_from 198.51.100.0/24; # placeholder: each Cloudflare range
      real_ip_header CF-Connecting-IP;

      add_header Strict-Transport-Security "max-age=31536000" always;
      add_header X-Content-Type-Options "nosniff" always;
      add_header Referrer-Policy "no-referrer" always;

      # The T3 usage hub never faces the internet (any letter case).
      location ~* ^/v0/management { return 404; }

      location /ws {
          proxy_pass http://192.168.1.10:3000;
          proxy_http_version 1.1;
          proxy_set_header Upgrade $http_upgrade;
          proxy_set_header Connection "upgrade";
          proxy_set_header Host $host;
          proxy_set_header X-Forwarded-For $remote_addr;
          proxy_set_header X-Forwarded-Proto https;
          proxy_set_header X-Forwarded-Host "";
          proxy_read_timeout 1h;
      }

      location / {
          proxy_pass http://192.168.1.10:3000;
          proxy_http_version 1.1;
          proxy_set_header Host $host;
          proxy_set_header X-Forwarded-For $remote_addr;
          proxy_set_header X-Forwarded-Proto https;
          proxy_set_header X-Forwarded-Host "";
      }
  }
  ```

  Before going live: check that the request log shows the real public client
  as `remoteAddress` and the proxy as `via` for proxied requests (not a
  Docker gateway, a Cloudflare address or 127.0.0.1), use Cloudflare's SSL
  mode Full (strict), and consider Cloudflare Access in front of the name,
  so the dashboard password is the second lock rather than the only one.

## Use it on your phone

The dashboard is responsive down to small phones and installs as an app:

1. Open the dashboard's HTTPS address on the phone, for example
   `https://dashboard.example.test`, and sign in with the dashboard username
   and password. Password managers (iCloud Keychain, 1Password, Google
   Password Manager) offer the saved login and fill both fields.
2. Install it as an app: on iOS open the Share menu in Safari, then choose
   Add to Home Screen; on Android Chrome use the Install app button
   (Settings > Home screen app, or the browser menu). The installed app
   opens full-screen and follows the same light/dark setting.
3. The installed app on iOS keeps its own sign-in, separate from Safari, so
   sign in once more there; Remember me keeps it signed in.

No usage readings are stored on the phone: with no connection the installed
app shows an Offline card with Try again instead of last-known numbers.

## iPhone app

The app in [`ios-app/`](../ios-app/) is the whole dashboard, with the [hologram view](#hologram-view)
drawn by the phone's own graphics instead of the browser. It needs iOS 27.1 and a dashboard address
with HTTPS.

1. Enter the address you use for the dashboard, then sign in as in the browser. The app keeps the
   address, your sign-in for as long as the dashboard allows, and your camera choice. **Forget saved
   address** deletes all three.
2. Open **Hologram** on Home or Analytics. The scene covers the whole display. Its controls fade
   after a few seconds; tap to bring them back.
3. **Track** asks for the camera once for each saved address. Hand gestures stay off until you turn
   them on under Settings > Fine tuning > Hands.

The pages use the whole display and arrange themselves as in the installed web app, also on a folding
iPhone in each of its positions. To open another dashboard, choose **Change address** in the account
menu or on the sign-in page. A page that lacks this entry, such as an older dashboard, gets a small bar
with the same controls at the bottom.

The scene stays the way you drag it. Tap twice to straighten it again.

When the app was in the background for a while, iOS may close the page inside it to save memory. The app
opens that page again when you come back. It also tries again by itself when your network returns.

## Native trays

The Mac menu bar app and the Windows tray app show the same accounts and
usage, with Claude launch controls. Both honour only the "Show in tray" switches. Each
tray pairs once over the trusted local network: the password is sent once,
the new key must answer before anything is saved, and the stored password is
then deleted. A password change on the dashboard leaves paired trays signed
in. Re-pair replaces the key only after the new one works and is saved, and
Disconnect revokes the key and returns to the first-run screen.

- **Sign-in screen.** Both trays replace the list with a sign-in screen on
  first run, after a remote sign-out, during Re-pair and after Disconnect.
  It covers the setup code, pairing in progress, "not on your local
  network", "pairing is turned off", wrong password with tries left, rate
  limited with a countdown, unreachable or wrong address, the upgrade from a
  stored password, signed out (revoked, sign out all devices, expired), and
  success with the hand-off into the list. A new tray starts with an empty
  address field (placeholder `http://`).
- **Mac menu-bar setting.** Settings > Menu bar chooses which reading the
  menu bar shows: any provider in the data, or Nothing for the icon alone;
  the Claude account when Claude is chosen; and Used or Remaining of the
  5-hour window, else the weekly one. Codex and Antigravity follow the active
  account. A reset-pending or unavailable reading shows the icon with no
  number, never 0%.
- **Reopening the trays.** On the Mac, click the menu-bar glyph (clicking it
  again closes the panel), relaunch the app from Spotlight, Launchpad,
  Finder or the Dock, or press Option-Command-A from any app (on by default;
  Settings > Open shortcut can turn it off). On Windows, use the Start menu
  or Desktop shortcut, or press Ctrl+Alt+A while the tray runs (optional;
  Settings > Keyboard shortcut). A second launch hands over to the running
  tray (single instance) and shows its panel.

The [Mac guide](../macos-bar/README.md) and [Windows guide](../windows-bar/README.md)
describe private storage, startup preferences, compatibility aliases and
rollback.

## AAC Landscapes for the Mac

[`macos-landscapes/`](../macos-landscapes/) is a separate full-screen app with the eight landscapes
alone. It shows sample readings and connects to no dashboard. **Follow** tracks your head with the
Mac's camera, and the pictures stay on the Mac. The camera stops while another app is in front, the
screen is locked or the display sleeps, and Follow goes on when you return. The Landscape and View
menus list every scene and control with its key.

## Update apps, Retry failed and Cancel

**Update apps** (the header button, with results in Accounts & Settings)
starts one allowlisted, asynchronous job for twelve apps: Antigravity CLI,
Muse Code, OMP, Codex CLI, Codex Desktop, Claude Code, Claude Desktop, ZCode,
the T3 ACP adapters, T3 Code with its installed server runtime, Grok Build and
Mistral Vibe.
Grok Build is updated only through its standard
install (`~/.grok/bin/agent-host`, or `agent-host.exe` on Windows). Mistral Vibe
is updated only through its uv tool install (`uv tool upgrade mistral-vibe`);
a copy installed any other way is reported, not changed. If uv loses Vibe during
an update, the row says Vibe is broken and names the commands that repair it.
The Cursor CLI
moved to Grok Build and is no longer updated or checked. The dashboard computer runs its pinned agent locally; each remote
computer runs its own pinned agent over SSH. Every run reports one result row
per app on every computer (twelve rows per computer). A usable pinned agent is
required for remote updates. Absent apps are skipped; per-app readiness checks
tell unknown from failure, and an unreachable computer reports Unknown rows.
Only CLI instances running in a terminal are stopped and reopened idle; background
sessions (T3's agents, a `claude -p` from a script, services) are never stopped and
keep their version until they start again, except Windows Codex CLI: when a newer npm version is
verified, Update apps forces its package processes to stop so locked files can
be replaced. Background work is not replayed; its result says to start those
sessions again. The Antigravity CLI is held at the newest reviewed
build, so the managed runtime never meets an unreviewed version. No update runs merely
by opening the dashboard or reading its status.

For a Windows desktop app reopened by its executable path, the updater reads
the running instance's environment before closing it. The new process keeps
profile settings and drops Electron and Crashpad runtime keys.

**Two Antigravity instances share one Google sign-in on a Mac.** Antigravity
keeps that sign-in in one login-keychain entry per user, not one per instance,
so two T3 Antigravity instances on the same Mac (one per Google account) hold
the same entry: whichever signed in last is the account both report, and two
runtimes renewing it at the same moment can sign the other out. One sign-in
per instance needs a change in T3 or Antigravity, not here. Until then, signing
in to one instance again signs the other in as that account.

On Linux the updater checks for a running app from each relaunch. This also
works when a wrapper exits before the app or the app runs in a nested systemd
cgroup. If the updater cannot verify the relaunch, the row reads
**Updated, restart failed** and you can open the installed app yourself.

**Computers run at the same time.** Each computer runs up to four independent
updates together, with live progress. Shared installers and Codex runtime work
stay serialized; Codex Desktop follows its CLI, and T3 waits for every other
app. A computer that does not finish within its time limit (33 minutes)
reports its remaining apps as Unknown, so
one stuck computer never holds the others back.

**Cancel** is offered while a run is going. It is acknowledged at once and
nothing running is killed: each computer finishes its active apps, then
reports every app it has not started as skipped ("Skipped: cancelled"). A
computer still preparing its agent skips all its apps. Cancel never promises
an undo.

**Retry failed** is offered when the last finished run left any row failed or
unknown. It starts a new job for only those rows, on the computers where they
failed, through the same native agent and guards as Update apps; every
other app and computer is left alone. The Update apps line counts the run:
for example "84 results, 72 updated, 8 current, 3 failed, 1 unknown". A retry
job's table lists only the computers it reruns.

## The optional second Linux computer

A second Linux computer can take part without AI Account Center installed on
it and without running a dashboard there. The dashboard reaches it only over
an SSH alias fixed in source; hosts and aliases are not configurable. The
dashboard's user needs that alias to be reachable without a prompt.

- **Update apps.** The pinned native agent runs the same Rust updaters with
  `platform: "ubuntu"`. No helper files are copied or installed.
- **Analytics.** The pinned agent's read-only `scan-usage` verb scans Claude
  Code, Codex, T3 shadow homes, OMP, Muse Code, zcode and Antigravity logs and
  reports them under that computer. Extra usage-log roots can be set in
  Settings (POSIX paths).
- **Accounts.** A quota source belongs to a provider account. This computer
  can supply a fallback reading from its own existing sign-in when the
  verified account identity matches, without adding a row or moving the
  primary source. An explicit primary source there uses `platform: "ubuntu"`
  with that computer's `sshHost`.
- **Never there.** Key storage, sign-in and Claude desktop flows do not run there.

## Antigravity on Ubuntu

Antigravity limits are read only through `agy usage`, and banked resets only
through `agy`'s own local server, both run by the AAC agent on the dashboard
computer. AI Account Center never calls Google's internal
Antigravity APIs, and the Antigravity plan text, Google AI credits and project
fields are no longer shown anywhere.

### See an account

Home shows one row for each saved Antigravity profile and one for the live
login, with the 5-hour window when the account has one and the weekly window
otherwise. The live login on Ubuntu is marked Active.

### Use a banked reset

Details lists the account's banked resets with Google's name, the limits each one
refills, how many are left and when it expires. When Google says one can't be used
yet, the row says why. **Use reset** asks once more, checks that the reset is still
exactly the one you confirmed, and spends one. This needs an account signed in through
AI Account Center; other rows say so.

### Sign in again

**Sign in again** starts `agy login --no-browser` on the computer that keeps
that row's login. The account must be the one the row names; another account is
refused and nothing is saved over it. When the live login is that same account,
it is renewed in place.

### Add another account

**Add** starts the same sign-in for a new saved profile. A copy is kept only for
an account confirmed moments before the save.

### Remove one

Deleting a saved profile deletes its saved login, with no trash. The live login
cannot be removed from the page.

### A row that cannot be read

A login `agy` reports as signed out, or on a plan without quota, is shown as
that, and the old reading is dropped rather than shown as current. When
Antigravity's own login on Ubuntu cannot be read and no saved copy stands in,
the entry's row stays beside the other accounts, so that you can see something
could not be read. A saved copy stands in only while its reading is fresh.

On the dashboard computer,
`ai-account-center antigravity signin <profile>` does the same work. It accepts
the login `agy` 1.6.4 writes and confirms the account through the step the page
uses, so it needs no `id_token` in the file.

## Platforms

| Component | Platform and requirements |
| --- | --- |
| Dashboard server / CLI | Node.js 22.13+ or 26 (CI uses 26) on Linux, macOS or Windows; local source builds also need Bun and the Rust/wasm-pack toolchain below |
| Browser dashboard | A current browser on a computer or phone (Chrome, Edge, Firefox or Safari); served by the dashboard server |
| iPhone app | iOS 27.1+; source installation needs Xcode 27.1+, Bun and your own signing team |
| Mac menu bar | macOS 26+, Xcode 26+ for source installation |
| AAC Landscapes | macOS 27+ on Apple silicon; source installation needs Xcode 27+, Bun and a signing identity |
| Windows tray | Native .NET 10 WPF, Windows x64; source builds require an existing .NET 10 SDK |
| Saved Codex logins | Linux dashboard computer; an existing configured Codex runtime |
| Saved Antigravity profiles | Linux dashboard computer with the official `agy` CLI (see [Antigravity on Ubuntu](#antigravity-on-ubuntu)) |
| Usage collectors / app updates | Existing credentials and installed apps on the owner computer; Python 3 there (`/usr/bin/python3` on Linux and Mac, `python.exe` on Windows) and SSH from the dashboard computer for remote ones |
| Optional second Linux computer | `/usr/bin/python3`, reached over its fixed SSH alias for app updates, Analytics and verified usage fallback; no AI Account Center install, dashboard or managed account state |

Cross-platform source support does not make every account action available on
every host. The dashboard reports available capabilities. A container does not
provide another computer's provider sessions or native apps.

## Set up and run

The default dashboard bind is localhost. Specify a port when a fixed address is
needed; otherwise the command selects an available port. Linux does not open a
browser automatically. Configure the dashboard's own login before exposing it
to other computers:

```bash
ai-account-center dashboard --host localhost --port 3000 --no-open
```

Open the setup page from localhost. If the service prints a first-run setup code,
enter it there. That code is what a setup request from **another computer** has to
present: a setup page opened on this computer is not asked for it, so nothing else
stops a local process from claiming the admin session while the dashboard is
unconfigured. Set the password before the port is reachable from a network, and
keep `~/.ccs/auth/setup-code` private until it is.
Dashboard credentials are separate from provider logins. Existing
`CCS_DASHBOARD_AUTH_ENABLED`, `CCS_DASHBOARD_USERNAME` and
`CCS_DASHBOARD_PASSWORD_HASH` overrides remain compatible. Keep credentials and
hashes private. Browser requests use the same server origin and authenticated
session. Each tray pairs once with the dashboard password and then keeps its
own private device key; see the tray guides and the pairing section above.

Existing account/profile data remains under `~/.ccs/`. `--config-dir` and
`CCS_DIR` select that directory directly; legacy `CCS_HOME` selects an alternate
home and appends `.ccs`. Claude/Codex account services use existing profiles and
native login data. To save a current Codex native login without changing its source:

```bash
ai-account-center codex-auth import-default personal
```

Then open `ai-account-center dashboard` and go to Accounts to see the saved login
(`codex-auth show` was retired and only points there).

Additional provider collectors run on the host that owns the corresponding login.
Their source selection is the private `account-usage-sources.json` configuration,
or the newer `account-usage-accounts.json` (registry v2, several accounts per
provider) when that file exists; existing approved SSH aliases select remote
Mac/Windows agents, and a source saved as `platform: "ubuntu"` with the
second Linux computer's `sshHost` runs there (see
[the optional second Linux computer](#the-optional-second-linux-computer)). If a
primary source fails, the shared coordinator can use an existing sign-in for the
exact provider account on another configured computer. Credentials stay on their
owner host, and the pinned agent reads them over SSH. Verified readings keep
their original timestamps in a persistent cache; source outages can show cached
usage after restart.
Provider rate limits apply across native collectors and all alternate hosts for
the same identity. Sign-in warnings stay visible alongside recovered quota.
A first-ever unavailable source without a known identity stays unavailable.
Explicit source and lifecycle configuration is unchanged. Qwen Token Plan and
Muse Code portal quota use **Paste session** on the Accounts page, as does each
OpenCode Go account's own wallet: paste from that account's row and its wallet
balance shows as an extra line inside its own card. There is no separate
wallet card. A key without a pasted session shows no wallet line; a failed read
shows the last balance marked cached, or **Unavailable** when none was read; a
session whose workspace no longer matches shows nothing. AAC verifies the pasted cookie header before storing it with
owner-only permissions, then reads usage directly over HTTPS. Missing or expired
sessions show **needs sign-in**; the browser extensions and native hosts are not
required. Follow the [provider boundaries](system-architecture/provider-flows.md).
Do not copy account secrets into this repository or container images.

Claude desktop launch mappings use the private `claude-desktop-profiles.json`
configuration and the existing profile IDs. These are existing deployment
contracts, not generic account creation forms; another computer needs its own
valid sessions and configured launch mappings.

For native companions, build/install as the target user:

```bash
# macOS, from this checkout
cd macos-bar
swift build -c release
swift run ccs-bar-check
./Scripts/package_app.sh
./Scripts/install_user.sh --launch
```

```powershell
# Windows PowerShell, from this checkout
cd windows-bar
./scripts/Build.ps1
./scripts/Check.ps1
./scripts/Install.ps1
```

```bash
# macOS, from this checkout: AAC Landscapes as a disk image, then into Applications
zsh macos-landscapes/release.zsh target/landscapes
zsh macos-landscapes/release.zsh --install "target/landscapes/AAC Landscapes.dmg"
```

The build and the install check the app themselves. These checks run by hand on a Mac, after a change
to what they cover:

| Check | Covers |
| --- | --- |
| `zsh macos-landscapes/checks/bundle/tools.zsh` | How the scripts find Bun and Xcode |
| `zsh macos-landscapes/checks/bundle/start.zsh` | The start check at the end of an install |
| `zsh macos-landscapes/checks/bundle/install.zsh <disk image> <earlier signed app>` | The install and its undo, in temporary folders, also from another volume and when it is stopped after any step. It opens the app four times and needs an unlocked screen |
| `sh macos-landscapes/checks/rigid-motion.sh` | Head tracking, without a build |
| `bun KitSource/stage.mjs && zsh macos-landscapes/checks/metal.zsh <built app>` | The checks of the build once more, on an app that is already built |
| `zsh ios-app/Checks/app.zsh` | The iPhone app without its scenes: which addresses and links open, what the page may ask for, the web data of each address, when a lost page opens again, head tracking, hand gestures and the change between the page and a scene |
| `zsh ios-app/Checks/metal.zsh` | The iPhone app's scenes on the graphics chip: shaders, the order of the passes, sharpness, shadows and the change between pictures. It needs the graphics chip for itself |

For the iPhone app, open `ios-app/AAC.xcodeproj` in Xcode, choose your team under
Signing & Capabilities, select your iPhone and run the AAC scheme. The build packs the landscapes with
Bun.

On first run the tray asks for the dashboard address, then pairs with the
dashboard login; the stored password is deleted once the device key works.
Mac installs to `~/Applications/AI Account Center.app`; Windows installs to
`%LOCALAPPDATA%\AI Account Center\app\AIAccountCenter.exe`.
The [Mac guide](../macos-bar/README.md) and [Windows guide](../windows-bar/README.md)
describe private storage, startup preferences, compatibility aliases and rollback.
Windows source setup requires the [.NET 10 SDK](https://dotnet.microsoft.com/en-us/download/dotnet/10.0),
not only the runtime. Build/Check use an explicit `-Dotnet` path, an existing SDK
on PATH, or the existing private per-user SDK; installation stages the built app.
On Mac, `ai-account-center bar install --launch` can also build/install the native
sources included in the local package; `ai-account-center bar` opens the
installed app, and the dashboard runs separately.

## Current commands

| Command | Purpose |
| --- | --- |
| `ai-account-center dashboard` | Run the web dashboard; options `--host/-H`, `--port/-p`, `--no-open` |
| Dashboard setup and Settings | Manage dashboard login |
| `ai-account-center codex-auth import-default <name>` | Save the Codex login you are signed in to as a named login (`--with-history`, `--force`, `--force-while-running`); add, sign in again, list and remove are on the dashboard's Accounts page |
| `ai-account-center antigravity signin <profile>` | Sign in an Antigravity profile from a terminal on Ubuntu |
| `ai-account-center bar` | Mac: open the installed menu-bar app (start the dashboard separately); `install`, `uninstall`, `version` |
| `ai-account-center help` / `version` | Current command help / product version |

`--config-dir PATH` selects the existing account configuration directory.
Use `ai-account-center dashboard --help`, or `<command> --help` (codex-auth, antigravity, bar), for options.
`ccs` runs the same retained commands; **`ccs config` remains the dashboard alias**.
The [Codex guide](codex-auth.md) documents import/resource compatibility; account
activation is [retired](activate-in-place.md).

## Update and recovery

To update AI Account Center, keep a private configuration backup and the prior
local tarball/app, then update your clean product checkout on
`main`, install its locked dependencies and rerun the same
local installer:

```bash
git pull --ff-only
bun install --frozen-lockfile
./scripts/dev-install.sh --npm
```

Rebuild/reinstall native apps with their commands above. Rebuild a Docker
installation with its existing Compose command. Existing private account data,
native connections and startup preferences are retained; keep prior artifacts
and volumes for rollback. A visibility file written by this build adds
`trayHiddenAccountIds`; an older rolled-back build reads it as "could not be
read safely" until its next full save, so save the visibility once from the
rolled-back page if that matters. Local changes should be reviewed before pulling.
`ai-account-center update` is retired and cannot update from the upstream package.

Rolling back to an older build touches no account data. An older build
ignores newer per-computer analytics caches. The previous four-computer build
can still read the time zone, snapshot cleanup and original computers' log
sources from `dashboard-preferences.json`. Later computers' roots live in
`dashboard-preferences-extra-sources.json`; the new build merges them with
the primary file, including Settings changes made during rollback.

Update jobs retain the original four computers in
`app-updates/dashboard-job.json` and the full run in
`app-updates/dashboard-job-expanded.json`. The previous four-computer build
therefore keeps its 40 results, and the new build still accepts jobs written by
an older build. The expanded checkpoint records the original scope. The primary
copy includes it when it fits within the older build's read limit. After an
interruption the dashboard keeps saved results from both copies of the same job
and shows unrecorded results in the recovered scope as unknown. Only failed or
unknown results are offered for retry. Reading either copy never starts or
replays an update.
The usage source and registry files (`account-usage-sources.json`,
`account-usage-accounts.json`) keep their format, because a second Linux
computer's source is stored as `ubuntu` plus `sshHost`, which earlier builds
read and collect the same way.

## Existing CCS installations

Preserve `~/.ccs/`, `CCS_HOME`, profile/provider IDs, session aliases, native
messaging identities and account capsules. Adopting the new visible name does
not require renaming private directories or copying credentials.

Migration note (release 74): Antigravity limits now come only from `agy usage`
through the AAC agent. AI Account Center no longer calls Google's internal
Antigravity APIs (quota summaries, model lists, userinfo) and no longer
refreshes Antigravity tokens itself. The Antigravity plan text, Google AI
credits and project fields are no longer shown in the dashboard, the native
bars or `usage.json`; older agents and stored rows may still carry them, and
the dashboard accepts and ignores them. Store history is never deleted.

`ccsx`, `ccs-codex`, `ccsd`, `ccs-droid` and `ccsxp` are retained retirement-guidance
stubs. They no longer launch or route AI runtimes. `codex-auth use/switch` no
longer prints shell exports, and `codex-auth activate` is retired with account
switching. Use a provider's own CLI for an AI session. Old routing/API-profile/proxy examples
remain upstream history rather than current setup instructions.

The unused Claude launcher, shared Claude-config linker, old profile registry,
web-search/image hooks and local bar server commands have been removed.
`ai-account-center bar` opens the owned Mac app using its saved connection;
run `ai-account-center dashboard` (or `ccs config`) separately. The retired
`bar launch/serve/stop/status` commands report migration guidance. Old
`launch.json`, `bar.json`, `server.pid` and log files are left untouched and
are no longer read by the CLI or trays.

The following `config.yaml` sections are ignored and stay in existing files:
`websearch`, `global_env`, `continuity`, `copilot`, `cursor`, `thinking`,
`runtime`, `channels`, `browser`, `image_analysis`. Reads never rewrite an
old config; unrelated saves preserve these values. Fresh configs omit them.
Raw retired blocks are copied only when the complete saved YAML retains their
values. They are never serialized from parsed values. If a raw copy is unsafe,
the original bytes are saved beside the config in
`config.yaml.retired-<timestamp>-<content-hash>` before the retired sections are
omitted. A matching existing backup is reused. A failed backup refuses the save;
a later failed save names the backup so the original can be recovered. Active
sections retain the YAML library's reference handling, including cyclic aliases.

CLIProxy code, tests, paused-account handling and the `cliproxy`, `proxy`,
`cliproxy_server`, `quota_management` config sections are held for the
central-logins research. This does not enable a proxy service or add CLI commands.
The read-only T3 usage hub and the authenticated HTTP API remain available.

## Known limits

- Cursor usage is not available locally: it is server-side only, and reads as
  a fixed "no local usage log" entry in Included usage.
- Antigravity usage (T3 Code's Antigravity instances included) is read from
  its conversation databases on every computer, but only as far back as those
  databases keep it, and its model names are what Antigravity stored: a model
  with no listed rate (for example one known only by a numeric id) shows
  "Not logged" for cost, never a guessed price.
- Update apps Cancel granularity is one app per computer: each computer
  finishes the app it is on (installers are never killed) and skips the rest.
- The optional second Linux computer adds no quota rows by default and has no
  add, sign-in, key or switching control. It can provide a verified fallback reading from an existing supported
  sign-in or capsule. A missing sign-in, unknown identity or mismatched workspace
  remains unavailable; usage logs do not supply account credentials. Shared
  usage collection streams its helper bundle in memory and needs no manually
  copied helper files.
- Claude add, remove and restore read "coming" while the server's Claude host
  steps are off (the default); the default-profile
  refusal holds either way.
- Antigravity add and sign in again need the official `agy` CLI and
  `/usr/bin/python3` on the computer that keeps the login, plus a trusted
  connection for the pasted code. Muse Code usage comes from the existing `muse login` on the Mac;
  dashboard sign-in for Muse Code is off by default and reads "coming"
  (Re-check is live).
- Cursor, Muse Code and Qwen hold one account each. The other providers take
  up to 16 accounts per provider.
