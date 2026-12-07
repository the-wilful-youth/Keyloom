# Code signing: local development vs public distribution

This page covers **development signing** on your own Mac and the measurements behind Keyloom's signing rules.
Signing a public release with the project release certificate: [release-process.md](release-process.md).
Signing the update manifest (a separate Ed25519 key): [updates.md](updates.md).

**Developers, in short:** run `Scripts/dev-signing-cert.sh` once, then build with `Scripts/package-app.sh` or
`Scripts/bundle-app.sh`; `Scripts/sign-id.sh` picks the identity automatically (§2). Never ship a build signed with
this identity: `Scripts/package-dist.sh` refuses it. Ad-hoc builds work for a quick try, but permissions must be
granted again after every rebuild and the background agent can't be repaired after replacing the app (§7).

| Identity | Created by | Used for | Grants and background agent across rebuilds or updates |
|---|---|---|---|
| `Keyloom Local Development` (self-signed, login keychain) | `Scripts/dev-signing-cert.sh` | local builds on one Mac; refused by `package-dist.sh` | kept (same DR) |
| Free Apple Development certificate | Xcode → Settings → Accounts | local builds (picked first by `sign-id.sh` if present) | expected kept; changes when the certificate is renewed |
| `Keyloom Release` (self-signed, own locked keychain) | `Scripts/release-signing-setup.sh` | public releases only ([release-process.md](release-process.md)) | kept (verified for release upgrades 9 → 10 and 14 → 15) |
| Ad-hoc (`-`) | fallback when no identity exists | quick local tries; **unsupported for releases** | lost on every build; the agent can't be repaired after an in-place update |

Status: §§1–6 measured on 2026-12-06, macOS 27.3 (26C5056a), Apple Silicon, with a disposable test app
(`com.keyloom.signtest*`) and not with Keyloom itself. §7 (2026-12-07) corrects part of §1 and §4 with later
experiments and with Keyloom itself; read it first. Anything marked **untested** is an inference.
Raw logs were scratch files outside the repository and are not kept.

## 1. Summary

| Question | Ad-hoc (`-`) | Self-signed `Keyloom Local Development` |
|---|---|---|
| Designated requirement (DR) | `cdhash H"…"` (changes with every build) | `identifier "<id>" and certificate leaf = H"976bb0ef…"` (the same for every build) |
| launchd job runs after an in-place update, no re-registration | **no** (AMFI `c[5]p[1]m[1]e[0]`) | **no** (same failure) |
| launchd's "LWCR repair" on the next spawn | fails (`Unable to update LWCR with smd: 22`) | fails (same) |
| `register()` alone after the update | — | **no** (EX_CONFIG) |
| `unregister` → wait → `register` after the update | **no** (still killed) | only after launchd's repair spawn has run (§7); on its own, **no** |
| Moving a job that was registered ad-hoc to the certificate | **no**: BTM keeps the ad-hoc DR | — |
| Repair-and-verify reconcile (§7) | not recovered (§3a) | **yes**: 5/5 consecutive upgrades on a test app, plus two upgrades of Keyloom on the maintainer's Mac |
| TCC grant survives a rebuild | no (known) | **yes on one Mac**: held across 3 real-agent upgrades under launchd (§5) |

So the hypothesis "with a stable certificate, BTM's LWCR follows the DR, so updates just work" is **half right**:

- Even with a certificate, the LWCR that launchd enforces is a **CDHash list**: without a Team ID, BTM pins the exact executable. An in-place update always breaks the job until it is re-registered.
- With a certificate, re-registration refreshes the LWCR, but only once launchd's repair spawn has made BTM replace its record (§7; in §3b that spawn happened by accident, as the second kickstart). With ad-hoc it does not refresh at all. So `AgentService.reconcile` **needs** the stable identity, and it must trigger the repair itself (§7).

## 2. The local identity (`Scripts/dev-signing-cert.sh`)

- Self-signed RSA-3072 certificate, CN `Keyloom Local Development`, valid for 10 years, with `basicConstraints=critical,CA:FALSE`, `keyUsage=critical,digitalSignature` and `extendedKeyUsage=critical,codeSigning`.
- It is imported into the login keychain with `-T /usr/bin/codesign`. The key and the PKCS#12 exist only inside a `mktemp -d` 0700 directory during the import, and are deleted afterwards. Nothing goes into the repo.
- Certificate SHA-1 on the maintainer's Mac: `976BB0EF2543B7D88F4F2D5D2937CF98DB01B62C`. That is the `H"…"` in the DR.
- **No trust settings were changed.** `security find-identity -p codesigning` lists the identity as `(CSSMERR_TP_NOT_TRUSTED)`, and the `-v` (valid only) listing shows 0 identities. Even so, `codesign --force --options runtime --sign "Keyloom Local Development"` worked: no prompt, and `codesign --verify --strict --deep` passed. `add-trusted-cert` was not needed.
- Because the identity is not "valid", `find-identity -v` doesn't list it. `Scripts/sign-id.sh` (working tree) therefore falls back to the non-`-v` listing and signs by SHA-1 when no Apple Development identity exists. `SIGN_ID="Keyloom Local Development"` also works explicitly.
- Caveat: because of `-T /usr/bin/codesign`, any process running as this user can sign with the key through `codesign`. On this Mac that means any same-user process can sign a binary as `com.keyloom.agent` and inherit its Input Monitoring/PostEvent grants (RC-S1); acceptable only while you accept that risk for a development machine. Don't reuse this key as a release key (§6).

```
helper DR: designated => identifier "com.keyloom.signtest2.helper" and certificate leaf = H"976bb0ef2543b7d88f4f2d5d2937cf98db01b62c"
helper CDHash=313f155141b39c9cdfafd06e98668b82480573b3    (v1)
helper CDHash=8099a1873c6af772c61cbf48c17f6b62942d09db    (v2, same DR)
```

## 3. Experiment

The app (`SignTest.app`) calls `SMAppService.agent(plistName:)` with `register`, `unregister` or `status`. `unregister(completionHandler:)` is awaited, with a bound of 10 s, and then the status is polled until it leaves `enabled`. The job plist sits in `Contents/Library/LaunchAgents`, with `RunAtLoad false` and `BundleProgram` pointing at the nested `Contents/Library/LoginItems/SignTestHelper.app`. The helper writes `v1` or `v2` to `ran.txt` and exits 0. Both bundles are signed inside-out with `--options runtime`, like `Scripts/bundle-app.sh`. An "update" means rebuilding the whole app at the same path with the other helper binary. Each probe runs `launchctl kickstart gui/501/<label>`, then `launchctl print` and `/usr/bin/log show`.

### 3a. Ad-hoc (`com.keyloom.signtest`, repeated as a control with fresh ids `com.keyloom.signtest3`)

| Step | Result |
|---|---|
| v1 register + kickstart | ran `v1`, exit 0 |
| v2 in place, kickstart | killed: `OS_REASON_CODESIGNING` |
| kickstart again | `EX_CONFIG` (LWCR repair failed) |
| unregister (completion ok, status `notRegistered`) + register (`enabled`) + kickstart | **still killed** (signtest and signtest3) |
| `lsregister -f` + unregister + register | still killed |
| exact v1 restored (ad-hoc is deterministic: same CDHash `0a7e1777…`) + unregister + register | ran `v1` |

```
kernel AMFI: Launch Constraint Violation (enforcing), error info: c[5]p[1]m[1]e[0], (Constraint not matched) launching proc[vc: 10 pid: 96429]: …/SignTestHelper.app/Contents/MacOS/SignTestHelper, launch type 0
launchd [gui/501/com.keyloom.signtest.agent [96429]:] removing service since it exited with consistent failure - OS_REASON_CODESIGNING | Launch Constraint Violation …
launchd [gui/501/com.keyloom.signtest.agent [96429]:] Requesting LWCR update on next spawn
launchd [gui/501/com.keyloom.signtest.agent [97779]:] Requesting repair LWCR update: runs=2
xpcproxy Unable to update LWCR with smd: 22
launchd … Service could not initialize: Unable to get updated LWCR for (A5587388-…, (null), 501), error 0x16 - Invalid argument
backgroundtaskmanagementd registerLaunchItem: found existing item: uuid=A5587388-…, name=SignTestHelper, type=agent, disposition=[disabled, allowed, notified], identifier=8.com.keyloom.signtest.agent
```

`launchctl print` shows the same LWCR shape in every case, ad-hoc and certificate alike. launchctl redacts the hash values:

```
LWCR = {
    "reqs" => { "cdhash" => { "$in" => [ 0 = ] } }
    "vers" => 1
    "comp" => 1
    "ccat" => 0
}
```

### 3b/3c. Certificate (`com.keyloom.signtest2`, ids BTM had never seen)

| Step | Result |
|---|---|
| v1 register + kickstart | ran `v1` |
| v2 in place (same DR, new CDHash), kickstart | killed: `c[5]p[1]m[1]e[0]`, `OS_REASON_CODESIGNING` |
| kickstart again | `EX_CONFIG`, `Unable to update LWCR with smd: 22` |
| unregister + wait + register + kickstart | **ran `v2`** |
| v1 in place, kickstart | killed |
| `register()` only (no unregister) + kickstart | `EX_CONFIG` |
| unregister + wait + register + kickstart | **ran `v1`** |

```
backgroundtaskmanagementd Bundle identifiers from launchd plist ignored because the executable doesn't have a Team ID. Item=… identifier=8.com.keyloom.signtest2.agent
```

### 3d. BTM keeps the first registration's code requirement (it blocks ad-hoc → certificate)

The ad-hoc-registered `com.keyloom.signtest` item could not be taken over by a certificate build:

- **Same path.** Cert v1 in place, then unregister + register: still killed. After unregister, `lsregister -u` and deleting the bundle, the BTM records were still there (`sfltool dumpbtm`). A fresh cert build at the same path plus register was still killed (`found existing item`).
- **Different path.** `register error: … SMAppServiceErrorDomain Code=1 "Operation not permitted"`, `status: notFound`:

```
backgroundtaskmanagementd BTMCodeSignInfo.validateRequirement: validation failed: requirement=cdhash H"c17087f62ae3264d3b96387463ffba2fe84d550e", status=-67050
```

`c17087f6…` is the CDHash of the **ad-hoc v1 app** from the first registration. BTM stores the parent app's DR and checks later registrations against it.

Inference, consistent with every step above but not proven: BTM refreshes a job's LWCR on re-registration only when the registering app satisfies the stored DR. A certificate DR is satisfied by every build signed with that certificate. An ad-hoc DR is satisfied only by the identical build.

## 4. What this means for Keyloom on the developer's Mac (as of 2026-12-06; see §7 for what changed)

1. Sign every build with `Keyloom Local Development` and keep `AgentService.reconcile`, which unregisters, waits and re-registers on an identity change. Both are needed: §3b shows that neither the certificate alone nor `register()` alone is enough.
2. **The existing `com.keyloom.agent` / `com.keyloom.app` BTM records were created by ad-hoc builds.** Per §3d, the first certificate-signed Keyloom.app will probably not be able to re-register over them. That is **untested on Keyloom**: it is tested only on signtest. `unregister`, `lsregister -u` and deleting the app did not remove the BTM records. The only remedy observed short of that is the exact original ad-hoc build. Candidates the maintainer has to choose and run (**untested**, outside this agent's rules): `sfltool resetbtm`, which resets *all* background items for the user (logout or restart may be needed), or waiting to see whether BTM prunes items whose app has disappeared.
3. Left behind by this experiment: disabled BTM records `8.com.keyloom.signtest{,2,3}.agent` and `2.com.keyloom.signtest{,2,3}`, whose bundles are deleted. They do not run anything. Only `sfltool resetbtm` removes them.

## 5. TCC (requirement 5)

**Update 2026-12-07:** observed on the maintainer's Mac. A grant given once to cert-signed build b6 held under launchd
across the upgrades b6 → b7 → b8 → b9 without touching System Settings (agent log "agent running, 7 snippet(s)",
`--diagnose` preflight=true; 2026-12-07). One Mac, one macOS version, local
development certificate; not yet tested with the release certificate or on another Mac. The original plan follows.

A grant to a certificate-signed agent records the DR that `codesign -d -r- KeyloomAgent.app` prints:

```
designated => identifier "com.keyloom.agent" and certificate leaf = H"976bb0ef2543b7d88f4f2d5d2937cf98db01b62c"
```

The requirement doesn't include `anchor apple`, so the untrusted chain should not matter. tccd only has to evaluate the leaf hash and the identifier. **Untested.**

Minimal test for the lead (on the developer's Mac, after §4.2 is resolved):

1. Build A: `SIGN_ID="Keyloom Local Development" Scripts/bundle-app.sh`, install it, and record `codesign -dvvv … KeyloomAgent.app | grep CDHash` and `codesign -d -r- …KeyloomAgent.app`.
2. Grant Input Monitoring and Accessibility to the agent once. Confirm that the agent's preflight reports true (`keyloom agent status` or doctor).
3. Build B: any source change that alters the agent binary, such as the version string, signed the same way. Check that the CDHash differs and the DR is byte-identical. Replace the app in place and open it, so that reconcile re-registers.
4. Pass criteria: the agent runs under launchd **and** its preflight is still true **without** touching System Settings, and `/usr/bin/log show --last 5m --predicate 'process == "tccd"' | grep -i "Failed to match existing code requirement"` prints nothing.
5. Control, optional and destructive to the grant: an ad-hoc build B' should fail step 4 (known behaviour).

## 6. Public distribution: what the self-signed identity does not change

- **Nobody else trusts this certificate**, and each developer's Mac has its own key. A release signed with it is cryptographically valid, but Gatekeeper treats it exactly like an ad-hoc build. amfid logged the same line for both the self-signed and the ad-hoc test apps: `Code=-423 "The file is adhoc signed or signed by an unknown certificate chain"`. syspolicyd showed `(team: (null))`.
- **It is not notarized** (notarization needs a paid Developer ID). The first launch of a downloaded, quarantined copy is blocked as before, and users still have to use System Settings › Privacy & Security › Open Anyway ([installation.md](../user-guide/installation.md)). This was not re-tested with a quarantined download here, but nothing in the signature changes that path.
- **Updates of ad-hoc releases (§3a, §3d):** every update has a new DR. TCC grants must be re-granted (known), and the SMAppService agent can never be re-registered over the first release's BTM record. The update's agent would be killed at spawn until the user resets BTM. This makes ad-hoc releases incompatible with an SMAppService agent that is meant to survive updates. Measured on the test app; not tested on another Mac.
- **Updates of releases signed with one persistent self-signed release key (tested with the local development certificate standing in for a release key: the launchd job recovered on 10 consecutive upgrades of com.keyloom.agent, most of them with a tap-less test agent that needs no TCC, and the TCC grant held across the 3 real-agent upgrades b6 → b9; 2026-12-07; since then also verified with the release certificate for the upgrades 9 → 10 and 14 → 15 on the same Mac, see [testing.md](testing.md#validation-status)):** the DR stays constant across releases. TCC grants should survive, and reconcile should recover the launchd job after each update. That requires a dedicated release key held by the maintainer (not `Keyloom Local Development`), and that key must be backed up ([release-process.md](release-process.md)). Losing or rotating it changes the DR for every user, which is the same as an ad-hoc update. Users would still go through Open Anyway for every downloaded build.
- **Moving existing users from ad-hoc to self-signed** hits §3d: their BTM records keep the ad-hoc DR. Plan for a one-time manual step (BTM reset, or a new job label/bundle id), and document it in [troubleshooting.md](../user-guide/troubleshooting.md). **Untested** on a user Mac.
- A Developer ID release would add a Team ID. BTM would then honour `AssociatedBundleIdentifiers` (ignored now: "executable doesn't have a Team ID"), and it would probably use a team-based LWCR instead of a CDHash pin. **Untested:** no paid membership, by project policy.

## 7. Update 2026-12-07: the launchd repair spawn, and the repair-and-verify reconcile

Evidence: development records of 2026-12-07 and three experiments: plain re-registration, the reconcile below (E1)
and `SMAppService.loginItem` (E2). All on one Mac, macOS 27.3 (26C5056a),
signed with the self-signed identity of §2.

**Correction to §1/§3b.** Plain `unregister` → wait → `register` after an update failed on every consecutive upgrade
of a fresh test identity (3/3): BTM re-enabled its stored item (`found existing item … have LWCR=true`) and AMFI
killed the spawn again. The LWCR is refreshed only through launchd's repair path: the first spawn **after** the
10 s throttle logs `Requesting repair LWCR update`, smd calls BTM `invalidateLaunchItem`, and BTM replaces the item
(new UUID). That spawn still fails (`Unable to update LWCR with smd: 22`, `EX_CONFIG`), but a registration made
after it gets a fresh LWCR. The §3b recovery worked because its second kickstart was that repair spawn.

**`SMAppService.loginItem` is no alternative.** The same pinning and the same failure on 3/3 upgrades (E2). A login
item is relaunched automatically, so the repair spawn happens by itself, but a re-registration is still needed.

**The reconcile Keyloom ships** (`AgentService.reconcile`, `AgentMonitor.reconcileRegistration`, CLI
`keyloom agent start|restart|enable`):

1. Runs only from an installed copy (`/Applications` or `~/Applications`, not App Translocation), and only when the
   job's identity (executable CDHash + plist SHA-256) differs from the one recorded in
   `~/Library/Application Support/Keyloom/registered-<plist>`.
2. Unregister → bounded wait (10 s) → register → kickstart, and watch the spawn for up to 3 s.
3. If the system killed it (`last exit reason = OS_REASON_*`): wait 11 s (launchd's throttle), kickstart once more
   (the repair spawn), wait 1 s, unregister → register again, kickstart and check again.
4. Still killed: a clear error; the record is not written, so the next app launch or `keyloom agent start` retries.
   Otherwise the identity is recorded. At most one repair cycle, about 15–25 s, on the first launch after an update.

Measured: 5/5 consecutive upgrades of a test identity passed on the first `agent start` (13.6–15.2 s each), and a
deliberately corrupted build was rejected without writing the record (E1). On the maintainer's Mac, the patched
build replaced Keyloom's stale BTM record, which an ad-hoc build had created, and the agent ran under launchd; a
following upgrade to a re-signed build also passed. No `sfltool resetbtm` and no user step was used. That
observation contradicts the inference at the end of §3d for this path (§3d did not trigger a repair spawn); it is
one Mac and one occurrence.

**Limits, stated plainly:**

- The repair path is **undocumented** launchd/BTM behaviour. Apple documents only "re-register, and unregister first
  if the executable changed" (SMAppService.h). A macOS update may change it.
- Tested on one Mac, one macOS version (27.3), self-signed signing only. Not tested on macOS 14/15, on another Mac,
  or with Developer ID.
- **Ad-hoc builds are not repaired.** Their DR and LWCR are the CDHash, and §3a shows the same sequence failing.
  Public releases therefore have to be signed with one persistent certificate from the first release on (§6;
  docs/development/release-process.md).
- The login starter (`com.keyloom.agent.login`) is spawn-verified like the agent since the D1 fix (2026-12-07); a real logout/login after an update is untested.
- TCC across an update with a stable certificate (§5): held across 3 upgrades on one Mac.

