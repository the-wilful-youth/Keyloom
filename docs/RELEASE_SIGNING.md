# Release signing

How public Keyloom releases are signed with the project's persistent self-signed identity, **"Keyloom Release"**,
and how that key is protected. This is separate from development signing ([SIGNING.md](SIGNING.md):
`Keyloom Local Development`, login keychain, `Scripts/sign-id.sh`), which stays unchanged for local builds.

Status (2026-12-07): the scripts were tested on macOS 27.3 with a **disposable** keychain and certificate only
(§6). The real release keychain and certificate do not exist yet; creating them is the maintainer's step (§2).

## 1. Why the key needs protecting

Every Keyloom bundle's designated requirement (DR) is `identifier "<id>" and certificate leaf = H"<leaf SHA-1>"`.
TCC (Input Monitoring, PostEvent, Accessibility), the BTM record of the background agent and the agent's XPC peer
check all pin that DR. Whoever can sign with the release key can therefore produce a binary that every user's Mac
treats as *the* Keyloom agent: it inherits the user's keystroke grants (RC-S1, docs/SECURITY_AUDIT.md) and passes
the XPC peer check (S-12, docs/SECURITY_REVIEW.md). The development identity is imported with
`-T /usr/bin/codesign` into the always-unlocked login keychain, so any same-user process can sign with it without
a prompt. That is tolerated for one development Mac; it is not acceptable for the release key.

| | Development (`Keyloom Local Development`) | Release (`Keyloom Release`) |
|---|---|---|
| Created by | `Scripts/dev-signing-cert.sh` | `Scripts/release-signing-setup.sh` |
| Keychain | login (unlocked while you are logged in) | own keychain, password-protected, locked except while signing |
| In the keychain search list | yes, so `sign-id.sh` finds it | no: `sign-id.sh` never finds it; `codesign` gets `--keychain` |
| Private key exportable | yes | no (`-x`); the encrypted offline backup is the only other copy |
| Used by | `bundle-app.sh`, `package-app.sh` (auto-selected) | `Scripts/release-sign.sh` only |
| Accepted by `package-dist.sh` | refused | the only identity accepted |
| Scope of a leak | this Mac | every user's Mac |

## 2. One-time setup (maintainer)

Step-by-step commands, including the update-manifest key and the offline backups: [KEY_CEREMONY.md](KEY_CEREMONY.md).

1. Prepare the backup medium: an encrypted disk image or an encrypted USB drive, mounted, e.g.
   `hdiutil create -size 20m -fs APFS -encryption AES-256 -volname KeyloomKeys ~/KeyloomKeys.dmg`, then open it.
   Not inside the repo, not in a cloud-synced folder (iCloud Drive, Dropbox, …).
2. Run, from a terminal:

   ```sh
   Scripts/release-signing-setup.sh --backup /Volumes/KeyloomKeys/keyloom-release.p12
   ```

   You type two secrets, each into the prompt of the tool that needs it (never in argv, files or logs):
   - the **keychain password** (`security create-keychain` asks twice). Store it in your password manager.
   - the **backup passphrase** (`openssl` asks twice): long and unique; it is the only way to recover the key.
3. The script prints the certificate SHA-1. Record it: `echo <SHA-1> > Packaging/release-signing-sha1.txt`
   (public information, it is in every release's DR) and commit that file.
4. Copy the backup to a second offline medium, eject both and store them apart. Never upload it anywhere.

What the setup does: generates an RSA-3072 self-signed certificate (CN `Keyloom Release`, code signing only,
20-year validity; the leaf hash, not the validity, is what Macs pin) inside a 0700 temp directory; creates
`~/Library/Keychains/keyloom-release.keychain-db` (override with `--keychain` or `KEYLOOM_RELEASE_KEYCHAIN`;
no spaces) with lock-on-sleep and a 300 s inactivity lock; restores the keychain search list if `security` changed
it; imports the key **non-extractable** with only `/usr/bin/codesign` in its ACL; writes the AES-256 PKCS#12
backup (PBKDF2, 600,000 iterations); deletes the temp files; locks the keychain (right after the import, so it is
already locked while you type the backup passphrase, and again on exit). If any step fails or is interrupted
(error, Ctrl-C, TERM, HUP) after the keychain was created, it deletes that keychain and any backup it wrote, so a
key never exists without its backup (tested, §6). It refuses a keychain or backup path inside a git work tree.
No trust settings are
changed (the certificate shows as `CSSMERR_TP_NOT_TRUSTED`, which `codesign` accepts, as with the dev identity).

## 3. Signing a release

```sh
Scripts/release-sign.sh [--universal] [--out DIR]   # same options as Scripts/package-app.sh
Scripts/package-dist.sh [--out DIR]                  # ZIP, DMG, SHA256SUMS.txt
```

`release-sign.sh` first runs a warm-up build signed ad-hoc (no key involved), so the keychain is not unlocked
during the long compile. Then `security unlock-keychain` asks for the keychain password, `package-app.sh` reruns
(the build is a no-op) and signs agent, CLI and app with `SIGN_ID=<release SHA-1>` and
`--keychain <release keychain>` (via `KEYLOOM_KEYCHAIN`, read by `bundle-app.sh`). On every exit (success, error,
Ctrl-C, TERM) a trap locks the keychain again. On the test the signing-phase rebuild was a no-op (0.4 s) and the
whole run, warm-up included, took 40 s; the unlocked window itself was not timed.

`package-dist.sh` extracts the leaf certificate of the app, the bundled CLI and the nested agent and refuses to
package unless all three match `Packaging/release-signing-sha1.txt` (or `KEYLOOM_RELEASE_SHA1`). Ad-hoc,
`Keyloom Local Development`, Apple Development and any other certificate are refused, as is a missing or malformed
SHA-1. If a run is interrupted, `--out` may hold the ad-hoc warm-up copy; `package-dist.sh` refuses it.

## 4. Backup, restore, rotation

**Restore** (new Mac, lost keychain): mount the backup, then

```sh
Scripts/release-signing-setup.sh --restore /Volumes/KeyloomKeys/keyloom-release.p12
```

It asks for the backup passphrase and a new keychain password and recreates the same identity (same SHA-1, so
the same DR). macOS `security import` cannot read openssl 3's AES PKCS#12 (measured: "MAC verification failed"),
so the script converts it to a short-lived 3DES transport file inside the 0700 temp directory.

**Key loss without a backup, or a rotation** (e.g. after a suspected compromise) changes the leaf hash and so the
DR, for every user, once: their TCC grants no longer match (they re-grant Input Monitoring and Accessibility), BTM
holds the old requirement for the background job (docs/SIGNING.md §3d/§7: expect the repair path or a manual BTM
reset; untested for a certificate-to-certificate change), and an agent from the old release rejects the new app
over XPC until it is restarted. Plan for it: announce it in the release notes and CHANGELOG, update
`Packaging/release-signing-sha1.txt`, and document the re-grant in docs/TROUBLESHOOTING.md. After a compromise,
rotate anyway: there is no revocation for a self-signed certificate, so old builds signed by a leaked key stay
"valid" on users' Macs. Rotating to a new key needs a new keychain path (the setup refuses to overwrite one).

## 5. Residual risks

- **While the keychain is unlocked** (the seconds of the signing step, or up to 300 s if a run is killed with
  SIGKILL), any process of the same user can call `codesign --keychain … --sign <SHA-1>` without a prompt (the
  ACL trusts `/usr/bin/codesign`, not the caller). Measured on the disposable keychain: an unrelated process signed
  `com.keyloom.agent` while unlocked.
- **While locked**, `codesign` from another process makes macOS show an unlock dialog in your session (observed).
  Typing the password there unlocks the keychain for that process. Only ever type the release password into
  `release-sign.sh`'s terminal prompt, right after you started it; cancel any other prompt for this keychain.
- **A compromised user account defeats this**: a keylogger or a tampered `release-sign.sh`/`security`/PATH can
  capture the password or sign during the window. This design removes the *silent, always-available* access of the
  dev identity; it does not stop every same-user attack.
- Recommended: sign releases from a dedicated, clean macOS user account (or a separate Mac) that runs nothing else,
  checks out the tagged commit fresh, and holds the release keychain; keep the daily-use account away from it.
- The key is non-extractable, but an attacker with the unlocked keychain can still *use* it; and the backup is
  only as strong as its passphrase and physical custody.
- `security import -P` receives the throwaway transport password in argv for under a second (it protects a file in
  a 0700 directory that is deleted right after); the keychain password and backup passphrase never do.
- Not tested: the real setup with a human at the prompts (the tests drove the prompts with `expect` in a pty),
  macOS versions other than 27.3, an Intel Mac.

## 6. Verification record (disposable keychain, 2026-12-07)

Test keychain `/private/tmp/claude-501/keyloom-relsign/test.keychain-db`, throwaway passwords generated in-process
and fed through `expect`, never printed (`grep` of every log for them: 0 matches). Lock state read with
`SecKeychainGetStatus` (non-interactive; `security show-keychain-info` on a locked keychain itself raises an unlock
prompt and returned `User canceled the operation`).

| Check | Result |
|---|---|
| setup: keychain created, search list | `security list-keychains -d user` identical before/after; keychain `locked` on exit |
| key ACL / exportability | ACL `applications (1): /usr/bin/codesign`; `security export` with the keychain unlocked: `SecKeychainItemExport: The contents of this item cannot be retrieved.` |
| backup | `PBES2, PBKDF2, AES-256-CBC, Iteration 600000`; `--restore` recreated the identity with the same SHA-1 |
| (a) locked, `codesign --sign <sha1> --keychain …` from an unrelated shell (first exploration keychain, same import flags) | unlock dialog appeared; after it was dismissed: `errSecInternalComponent`, exit 1, nothing signed |
| (b) `release-sign.sh` | exit 0; `Authority=Keyloom Release`; `release keychain locked` |
| (c) relock | success: `locked`; error (SHA-1 not in keychain, after unlock): exit 1, `locked`; Ctrl-C during the signing phase: exit 130, `locked` |
| (d) DR | `identifier "com.keyloom.agent" and certificate leaf = H"cab82cf1…"` (app and CLI likewise) vs dev `… H"976bb0ef…"` |
| (e) dev/release separation | with the release keychain unlocked, `sign-id.sh` picked `976BB0EF…` (dev); `codesign --sign <release sha1>` without `--keychain`: `no identity found` |
| `package-dist.sh` | accepted the release build; refused dev-configured SHA-1, no SHA-1, a dev-signed app, and a release app with an ad-hoc nested agent (`signed by leaf none`) |

Both disposable keychains were deleted with `security delete-keychain`; the user search list was unchanged.

Re-run (agent 2, 2026-12-07, macOS 27.3, OpenSSL 3.6.3), disposable keychains under
`/private/tmp/claude-501/keyloom-keyprep`, passwords generated and fed through `expect`, never printed (0 matches in
every log). Lock state via `SecKeychainGetStatus`; no unlock dialog appeared in any of these runs.

| Check | Result |
|---|---|
| setup success | exit 0, `locked`, search list identical; `locked` already at the backup prompt (after the lock-after-import fix; before it the keychain was `UNLOCKED` there) |
| setup failure (mismatched backup passphrase), Ctrl-C, `kill -TERM -<pgid>`, `kill -HUP -<pgid>` at the backup prompt | exit 1/130/143/129; keychain and backup file removed |
| setup `kill -TERM <pid>` (shell only) at the backup prompt | deferred by `sh` until openssl returns, then exit 143 and cleanup (keychain + the just-written backup removed). Before the HUP trap and backup cleanup were added, an unanswered prompt left the keychain unlocked |
| non-extractable | unlocked: `SecKeychainItemExport: The contents of this item cannot be retrieved.`; ACL `/usr/bin/codesign` only |
| `--restore` | same SHA-1 as the original; `locked` |
| `security find-certificate -c "Keyloom Release" -Z <kc>` on the locked keychain | prints `SHA-1 hash:`, no dialog, stays locked |
| `openssl pkcs12 -nokeys -clcerts \| openssl x509 -fingerprint -sha1` | same SHA-1, no `PRIVATE` block in the output |
| keychain/backup path inside the repo, or via a symlink into it | refused (`is inside a git work tree`) |
| `release-sign.sh` traps (stub `package-app.sh` in a copied tree; the real one was not run) | success, missing SHA-1, Ctrl-C, TERM to the shell, TERM/HUP to the group: exit 0/1/130/143/143/129, `locked` after each; `UNLOCKED` only during the signing step |
