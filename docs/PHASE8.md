# Phase 8 — Security, privacy and context safety

Status: **implemented, not runtime validated.** The threat model and source review are done; the agent-side guards are implemented with unit tests; the Settings UI (exclusions, pause, privacy) is implemented. Deferred tests: docs/VALIDATION_BACKLOG.md P8-*.

## What was built

| Area | What | Owner |
|---|---|---|
| Threat model | [THREAT_MODEL.md](THREAT_MODEL.md): assets, trust boundaries, attackers, threats, invariants, out-of-scope list | H |
| Source review | [SECURITY_REVIEW.md](SECURITY_REVIEW.md): 23 findings (1 high, 4 medium, 12 low, 6 info) routed to owners | H |
| IME guard | Matching pauses while the selected input source is an input method; refreshed on `kTISNotifySelectedKeyboardInputSourceChanged` | C |
| Context resets | Buffer reset on sleep/wake (IOKit power notifications; sleep never delayed) and screen lock/unlock (undocumented distributed notification names) (ARCHITECTURE.md ADR-16) | C |
| App exclusions | `excluded_apps` table (storage v3), loaded by the agent; bundle id resolved once per target-process change and only while exclusions exist. Settings → Expansion → Add App… and `keyloom exclude` | B, C, E, G |
| Insertion | `InsertionStrategy` abstraction with one implementation, `CGEventInsertion`. AX insertion deliberately deferred | C |
| Focus checks | Templates: typing generation + front window owner, before and after the counter commit. Plain snippets: typing generation, pause and Secure Input re-checked on the next run-loop turn | C |
| Agent state files | Owner-only, symlinks and oversized files refused (S-09) | C |
| Hardened runtime | All bundles (S-01; see PHASE9.md) | lead, I |

## Decisions

1. **No Accessibility permission.** AX insertion needs the broader Accessibility grant, there's no opt-in setting for it, and it would still need per-app shortcut erasing. When added, it must check `AXIsProcessTrusted()` and never prompt by itself.
2. **Front window owner via the window list**, reading owner pid and layer only; no Screen Recording expected (docs/PERMISSIONS.md, *verify*).
3. **Undocumented lock notifications are acceptable** because failure is safe: the next key or click resets the buffer anyway.
4. **Exclusions cost nothing when empty** and one lookup per app switch otherwise.
5. **Fix known defects when found:** S-01 (hardened runtime) and the sync conflict blind spot were fixed in this round.

## Security findings: where they stand

Per the agents' reports to the lead (2026-12-06). The lead keeps the authoritative resolution table in docs/SECURITY_REVIEW.md. "Fixed in code" means implemented and, where noted, unit-tested; **none of it is runtime validated**.

| Finding | Severity | Status | Runtime check |
|---|---|---|---|
| S-01 no hardened runtime | high, release blocker | fixed in the bundle scripts (all identities) | one re-grant, then the injection test (P8-7) |
| S-02 grapheme-only size caps | medium | fixed in code, tested (`combiningMarkFloodsHitTheUTF16Caps`, `combiningMarkHeavyTextHitsUTF16Caps`) | P8-9 |
| S-03 unbounded clipboard read | low | fixed in code | P8-9 |
| S-04 plain snippets without context re-check | medium | **partial**: the plain path re-checks typing generation, pause and Secure Input, not the front app | P8-8 |
| S-05 XPC connection-slot DoS | low | fixed in code, verified against headers; runtime behaviour unverified | P8-5 |
| S-06 app trusts spoofable status pid | low | fixed in code (pid ≤ 0 rejected; agent identity checked in the bundle) | P3-5 |
| S-07 export permission race | low | fixed in code, tested (`OwnerOnlyFile`) | P7-11 |
| S-08 directory/DB creation permissions | low | fixed in code | – |
| S-09 marker files: symlinks, unbounded size | low | fixed in code, tested | P8-11 |
| S-10 release builds honour `KEYLOOM_DB` | low | **accepted**, documented | – |
| S-11 environment markers trusted | info | fixed in code (`getppid() == 1` for the login starter) | P8-10 |
| S-12 agent trusts any enclosing bundle | medium with IPC v2 | **open**: pinning to the agent's own certificate for certificate-signed builds | – |
| S-14 import preview hides clipboard templates | low | fixed in code, tested | P7-8 |
| S-16 `reload --wait nan` | low | fixed in code | – |
| S-18 sensitive variables journaled for sync | medium | fixed in code, tested | P6-8 |
| S-19 conflict rows keep deleted content | low | fixed in code, tested | P6-8 |
| S-20 stale `sync_applying` | low | fixed in code, tested | – |

S-13, S-15, S-17 and S-21 … S-23 are info/low items documented in docs/SECURITY_REVIEW.md and docs/THREAT_MODEL.md.

## Limitations

- Nothing here has run with permissions. IME classification, sleep/wake behaviour, lock notifications and exclusions in Electron apps with helper processes are unverified.
- Synthetic keystrokes from other processes are matched like real typing (S-13, documented).
- Cursor placement still uses ← presses; AX caret placement not built.
- The per-app strategy table (ARCHITECTURE.md §13) waits for compatibility results (docs/COMPATIBILITY.md).

## Tests (automated, by target)

| Target | Relevant tests |
|---|---|
| `KeyloomCoreTests` (55 total) | `InsertionContext` acceptance and each rejection, unknown front app fallback, focus check armed only when the key target owns the front window, exclusions resolve once per target change, innermost app bundle path, agent state files owner-only / symlinks / oversize |
| `KeyloomStorageTests` | excluded apps and variable flags, UTF-16 caps, owner-only files and private directories |

## Deferred validation

P8-1 … P8-12, plus P0-2, P0-4, P0-5, P0-7 and the checks in THREAT_MODEL.md §7.

> Lead update: S-12 is fixed for certificate-signed builds (signer pinning in `AgentIPC.appPeerRequirement`); ad-hoc builds keep a documented residual risk. See docs/SECURITY_REVIEW.md "Resolution status".
