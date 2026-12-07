# Key ceremony (maintainer, once)

Creates the two long-lived release secrets:

- the **"Keyloom Release" code-signing identity** in its own locked keychain, plus an encrypted backup
  ([RELEASE_SIGNING.md](RELEASE_SIGNING.md));
- the **Ed25519 update-manifest key** ([UPDATES.md](UPDATES.md)).

Rules for the whole ceremony:

- You type every secret **only into the Terminal prompt that asks for it** (hdiutil, `security`, openssl).
  Never into chat, an issue, a commit, a file or a command line.
- Only paste back lines marked **public** below (SHA-1, public key, `VALID`).
- One step = one command. Run them in order, in one Terminal window, and stop at the first error.
- Three different secrets come up: the **image passphrase** (step 2), the **keychain password** and the
  **backup passphrase** (both step 6). Put each in your password manager as you choose it.

The scripts were tested only with disposable keychains and keys (RELEASE_SIGNING.md §6), never with a human at
the prompts.

## A. Preparation

1. Go to the repository.

   ```sh
   cd /path/to/Keyloom    # your clone of the repository
   ```

2. Check the OpenSSL version. It must start with `OpenSSL 3`. If it says `LibreSSL`, stop: the setup script
   needs OpenSSL 3 first in `PATH` (Homebrew `openssl@3`).

   ```sh
   openssl version
   ```

3. Check that no release keychain exists yet. Expected: `No such file or directory`.

   ```sh
   ls ~/Library/Keychains/keyloom-release.keychain-db
   ```

## B. Encrypted offline storage

Skip steps 4–5 only if you already have an encrypted volume for this. Then use its real mount point wherever
`/Volumes/KeyloomKeys` appears below.

4. Create an AES-256 encrypted disk image. hdiutil asks for the **image passphrase** twice. Save it in your
   password manager now.

   ```sh
   hdiutil create -encryption AES-256 -size 50m -fs APFS -volname KeyloomKeys ~/KeyloomKeys.dmg
   ```

5. Attach it. Enter the image passphrase. The last line of the output shows the mount point. Expected:
   `/Volumes/KeyloomKeys`. If it shows something else (e.g. `/Volumes/KeyloomKeys 1`), stop and tell the lead.

   ```sh
   hdiutil attach ~/KeyloomKeys.dmg
   ```

## C. Release certificate

6. Create the identity and its backup. You get four prompts, in this order:
   - `password for new keychain` and `retype`: choose the **keychain password** (password manager:
     "Keyloom release keychain").
   - `Enter Export Password` and `Verifying`: choose the **backup passphrase**. Make it long and unique, and use a
     separate password-manager entry. It is the only way to recover the key.

   ```sh
   Scripts/release-signing-setup.sh --backup /Volumes/KeyloomKeys/keyloom-release.p12
   ```

   The output ends with `certificate SHA-1: <40 hex digits>`. **Public:** paste that line to the lead.
   The script locks the keychain right after the import and again on exit. If it fails or is interrupted, it
   deletes both the half-made keychain and the backup. Then fix the cause and rerun step 6.

7. Show the certificate's SHA-1 from the keychain. This reads only the public certificate. It works while the
   keychain is locked and shows no dialog (tested). **Public:** paste the `SHA-1 hash:` line.

   ```sh
   security find-certificate -c "Keyloom Release" -Z ~/Library/Keychains/keyloom-release.keychain-db | grep SHA-1
   ```

8. Check that the backup opens with your passphrase. Enter the **backup passphrase**. The command prints only the
   certificate fingerprint, never the key (`-nokeys`). **Public:** paste the `sha1 Fingerprint=` line.

   ```sh
   openssl pkcs12 -in /Volumes/KeyloomKeys/keyloom-release.p12 -nokeys -clcerts | openssl x509 -noout -fingerprint -sha1
   ```

The lead checks that steps 6, 7 and 8 show the same SHA-1 (step 8 adds colons). Then the lead writes it to
`Packaging/release-signing-sha1.txt`. `Scripts/release-sign.sh` and `Scripts/package-dist.sh` read exactly that
file. It is public and gets committed.

## D. Update-manifest key

9. Generate the key pair on the encrypted volume. There is no prompt. The script refuses any path inside a git
   work tree, creates the directory with mode 0700 and the private key with 0600, and prints only paths and the
   public key. **Public:** paste the `public key:` line.

   ```sh
   swift Scripts/release-sign-manifest.swift --generate-key /Volumes/KeyloomKeys/update-key
   ```

10. Write a throwaway key-check manifest outside the repository. It is never published.

    ```sh
    mkdir -p /private/tmp/keyloom-keycheck && printf '%s\n' '{"version":"0.0.0-keycheck","build":0,"minimumSystemVersion":"14.0","url":"https://example.invalid/keycheck.zip","sha256":"0000000000000000000000000000000000000000000000000000000000000000","size":1,"releaseNotes":"Key check only, never published.","publishedAt":"2026-12-01T00:00:00Z"}' > /private/tmp/keyloom-keycheck/manifest.json
    ```

11. Sign it with the real private key. This writes `/private/tmp/keyloom-keycheck/manifest.json.sig` (a
    signature, public). Send the lead both files in that directory. They are not secret.

    ```sh
    swift Scripts/release-sign-manifest.swift --key /Volumes/KeyloomKeys/update-key/keyloom-update-private-key.b64 --manifest /private/tmp/keyloom-keycheck/manifest.json
    ```

**Lead's check, using only the public key from step 9.** Expected output: `VALID`. For a negative control, change
one byte of the manifest copy. It must then print `INVALID`.

```sh
PUB='<public key from step 9>'
swift - "$PUB" /private/tmp/keyloom-keycheck/manifest.json /private/tmp/keyloom-keycheck/manifest.json.sig <<'EOF'
import CryptoKit; import Foundation
let a = CommandLine.arguments
let key = try Curve25519.Signing.PublicKey(rawRepresentation: Data(base64Encoded: a[1])!)
let sig = Data(base64Encoded: try String(contentsOfFile: a[3], encoding: .utf8).trimmingCharacters(in: .whitespacesAndNewlines))!
print(key.isValidSignature(sig, for: try Data(contentsOf: URL(fileURLWithPath: a[2]))) ? "VALID" : "INVALID")
EOF
```

Then the lead replaces `PLACEHOLDER` in `Packaging/update-public-key.txt` with that public key (UPDATES.md).

## E. Close and back up

12. Detach the volume.

    ```sh
    hdiutil detach /Volumes/KeyloomKeys
    ```

13. Plug in offline medium 1 (a USB drive that never syncs to a cloud service). Copy the image onto it. Replace
    `<USB1>` with the drive's name as shown in Finder.

    ```sh
    cp ~/KeyloomKeys.dmg "/Volumes/<USB1>/KeyloomKeys.dmg"
    ```

14. Compare checksums. The two hashes must be identical.

    ```sh
    shasum -a 256 ~/KeyloomKeys.dmg "/Volumes/<USB1>/KeyloomKeys.dmg"
    ```

15. Eject medium 1.

    ```sh
    diskutil eject "/Volumes/<USB1>"
    ```

16. Repeat steps 13–15 with offline medium 2 (`<USB2>`).

17. Remove the key-check files.

    ```sh
    rm -rf /private/tmp/keyloom-keycheck
    ```

18. Optional: once both copies are verified, delete `~/KeyloomKeys.dmg` and attach a USB copy for each release.
    The release keychain stays in `~/Library/Keychains`, locked.

    ```sh
    rm ~/KeyloomKeys.dmg
    ```

Storage:

- Keep the two media in different places, away from the Mac.
- Keep the image passphrase and the backup passphrase in your password manager, plus a paper copy in a third
  place. Never store a passphrase with a medium.
- Write the public SHA-1 and the public key on the media labels, so each copy can be identified.
- Both keys share one container: anyone who has a medium and the image passphrase holds both.

## F. If a key is lost or leaks

**Release certificate.** The SHA-1 is pinned in every build's designated requirement.

- Lost keychain, backup intact: run `Scripts/release-signing-setup.sh --restore <p12>`. You get the same SHA-1;
  nothing changes for users.
- Lost with no backup, or a rotation after a leak: a new certificate changes the DR once for **every** user.
  - TCC grants (Input Monitoring, Accessibility) stop matching and must be re-granted.
  - The background job's BTM record keeps the old requirement and needs the repair path or a manual reset
    (untested for a certificate change).
  - An old running agent rejects the new app over XPC until it is restarted.
- A self-signed certificate cannot be revoked. Builds signed with a leaked key stay valid on users' Macs.
  RELEASE_SIGNING.md §4 has the full rotation steps.

**Update key.**

- Lost: existing installs can never verify another update. Users must download the next release manually.
  That release carries a new public key.
- Leaked: the attacker can sign manifests that existing installs accept until users reinstall manually. There is
  no revocation. Publish an advisory.
- Planned rotation works only through a release signed with the **old** key that already ships the new public
  key (UPDATES.md "Rotation").
