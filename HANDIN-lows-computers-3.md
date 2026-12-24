# HANDIN lows-computers-3

Head `de03f471374e7b49f8f8f944bba573595b051054` on `fix/aac-fu-lows-computers`.
`origin/land/dec24` at `a367ed2d3` is merged once (`ee38cd02b`).

## M1, the three tests of the product

The reader is a parameter of the real functions; no `cfg(test)` copy is left. Plant = the real function emptied with an early return, run `cargo test -p aac-agent --lib`, then `git checkout -- crates/aac-agent`, then green.

| plant | red line | run |
| --- | --- | --- |
| `desktop_unreadable_rows` emptied | `RESULT m1-signin-red red 101`, `signin::tests::a_windows_desktop_profile_without_a_readable_key_adds_the_health_step ... 1 failed` | [51518956721](https://github.com/sittingmongoose/ai-account-center/actions/runs/51518956721) |
| `unreadable_desktop_profiles` emptied | `RESULT m1-failover-red red 101`, `failover::claude::tests::desktop_unreadable_profiles_only_lists_manifest_profiles_with_email ... 2 failed` | same |
| `decrypt_cache_with` emptied | `RESULT m1-decrypt-red red 101`, the same two tests fail | same |
| all reverted | `RESULT m1-green 0`, `RESULT m1 0` | same |

Note: `decrypt_cache` itself is only wired, never read by a test now, so emptying it cannot be seen; I emptied the function the tests do read, `decrypt_cache_with`, which `decrypt_cache` delegates to. Not run on the Mac yet.

## Low 2, the Mac tooltip check

Open. The plant (delete `.trayHelp(help)` from the closed row) turns the check red: `RESULT mac-check-low2-red red 1` in [51522662431](https://github.com/sittingmongoose/ai-account-center/actions/runs/51522662431) and in [51520004157](https://github.com/sittingmongoose/ai-account-center/actions/runs/51520004157). Unplanted it is also red, and for the wrong reason: the tooltip string is not in the rendered tree. What I found: `HelpProbe` recorded nothing because `trayHoverSuppressed` is true in the preview and a body already built is never rebuilt when the flag flips; I removed the recorder from the product again and read the views instead (`PreviewRenderer.toolTips` walks `toolTip` and `accessibilityHelp`). That walk does find tooltips of the same window (`About, Settings and Quit`, `cursor usage details: windows, balances and reset times`) but never the closed money row's help, so `GlanceText`'s help is not in that tree. Two Mac runs used on the walk; the check stays red and I did not fake a green.

## Low 3, the Mac Antigravity key

The pick still reads the keyed window. Plant = `antigravityWindow(for:)` returns `meters.first`: `RESULT mac-check-low3-red red 1`, `DIFF live cells of live: shows ["21%", "21%"], the table says ["21%", "32%"]` in [51520004157](https://github.com/sittingmongoose/ai-account-center/actions/runs/51520004157). Unplanted the same check is green for the cells.

## Low 5, the Windows focus check

Done and accepted in the first hand-in (run 51510626908).

## The money rule

One rule in Home (`crates/aac-views/src/home/windows.rs`), proved by hand in `crates/aac-views/tests/home_money.rs`; the shared table (`tests/fixtures/tray-shared-rows.json`) carries every row of that test on, off and cached, copied one line per case as `the_trays_table_is_what_the_producers_send_and_home_shows` prints it. Both trays read it.

| known | Home | Mac | Windows |
| --- | --- | --- | --- |
| left | `$7.66` | `$7.66 left` | `7.66 USD left` |
| left and limit | `$7.66 of $20.00 left` | `$7.66 of $20 left` | `7.66 USD of 20 USD left` |
| used | `$3.25 used` | `$3.25 used` | `3.25 USD used` |
| used and limit, spend | `$3.25 of $20.00 spent` | `$3.25 of $20` | `3.25 of 20 USD` |
| used and limit, extra usage | `$3.25 used` beside `of $20.00` | `$3.25 of $20` | `3.25 of 20 USD` |
| percent | `40% used` | `40% used` | `40% used` |
| limit | `Limit $20.00` | `Limit $20` | `Limit 20 USD` |
| nothing | `Unavailable` | `Not reported` | `Unavailable` |
| switched off | `Off`, numbers beside | `Disabled`, numbers beside | `Disabled`, numbers beside |

Runs: Linux fmt, clippy, `aac-views` and the table green in [51520003941](https://github.com/sittingmongoose/ai-account-center/actions/runs/51520003941) (head `6536d9617`); Windows 1068 checks, 0 failed in [51524304935](https://github.com/sittingmongoose/ai-account-center/actions/runs/51524304935) (head `94f371bc0`). The Mac was still red on two `money detail` rows at [51522662431](https://github.com/sittingmongoose/ai-account-center/actions/runs/51522662431): `money-balance-left-and-used-off` and `money-extra-left-and-percent-off` showed `false` where the table says `true`, because the switched-off sub named the leading number only. `de03f4713` adds every known number beside `Disabled`; that fix is not yet run.

## Limits

- The Mac money rule and the Mac M1 plants are not proved on this head; the last Mac run is the one above.
- Low 2 stays open with the finding above.
- The tray words are hand-written (`trayWords.amounts`); the table test checks that each is a phrase Home really shows and that it differs from Home's words, not that the tray renders it — that is what the two tray checks do.
