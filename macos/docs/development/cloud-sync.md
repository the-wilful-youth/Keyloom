# Sign-in sync (Google Drive, OneDrive)

Keyloom can sync through a Google or Microsoft account instead of a shared folder. The sync engine, its end-to-end encryption and conflict handling are the same as folder sync ([sync.md](../user-guide/sync.md)); only the transport differs. Google and Microsoft store encrypted files they can't read. Apple (CloudKit) is not offered: it needs the paid Apple Developer Program.

Status: **unit-tested against fakes only.** Nothing here has run against the live Google or Microsoft APIs yet; see *Validation* below.

## How it works

| Piece | Where | Role |
|---|---|---|
| `CloudProvider`, `OAuth`, `AccessTokenProvider` | `Sources/KeyloomCloud/OAuth.swift` | OAuth 2.0 authorization code + PKCE (RFC 7636) with a loopback redirect (RFC 8252). Refresh token in the Keychain (service `com.keyloom.cloud`); access tokens in memory only |
| `LoopbackReceiver`, `CloudSignIn` | `Sources/KeyloomCloud/SignIn.swift` | Listens on `http://127.0.0.1:<random port>` for the browser's redirect, checks `state`, exchanges the code |
| `GoogleDriveTransport` | `Sources/KeyloomCloud/GoogleDriveTransport.swift` | Files in the hidden **appDataFolder** (scope `drive.appdata`): Keyloom can't see the user's other files, and they can't see Keyloom's |
| `OneDriveTransport` | `Sources/KeyloomCloud/OneDriveTransport.swift` | Files in the **App Folder** (`/drive/special/approot`, scope `Files.ReadWrite.AppFolder`), shown to the user as *Apps/Keyloom* |
| `CloudSync` | `Sources/KeyloomAppModel/CloudSync.swift` | Picks the transport for `sync.json`'s `provider`, shares one token provider per account |

- **Only the app links KeyloomCloud.** The background agent and the `keyloom` CLI contain no network code; `keyloom sync run` refuses a provider sync.
- **"Real-time" means polling.** Push notifications from Drive or Graph need a public HTTPS server, which Keyloom doesn't run. While Keyloom is open it polls the provider's change feed every 30 s (Drive `changes`, Graph `delta`) and syncs when something changed; local edits are pushed within seconds, as with folder sync.
- **Every Mac signs in to the same account** and enters the sync password, exactly like joining a folder sync. Keyloom's app folder is per account (and, for Google, per OAuth client).
- Turning sync off signs out on this Mac (deletes the refresh token). The grant itself stays in the account until the user removes it: Google <https://myaccount.google.com/permissions>, Microsoft <https://account.live.com/consent/Manage>.

## Registering the OAuth clients (maintainer, once)

The file formats every storage shares, for another implementation: [sync-format.md](../../../docs/sync-format.md).

**Key file.** Both transports implement `SyncKeyFileStorage` (Drive: `sync-key` in `appDataFolder`; OneDrive: `keyloom-sync/v1/sync-key`), as `FolderTransport` does. The file holds the group's key locked with the sync password (`SyncPassword`); `SyncEngine` keeps it in step before every run. See [sync-format.md](../../../docs/sync-format.md#sync-password-and-key-file).

A build without client IDs hides sign-in sync entirely. Client IDs are public identifiers, not secrets; Google's "client secret" for a desktop app is not confidential either (Google's documentation says so for installed apps), but keep both out of issues and chat anyway.

### Google

1. <https://console.cloud.google.com/> → create a project (e.g. *Keyloom*).
2. **APIs & Services → Library → Google Drive API → Enable.**
3. **OAuth consent screen:** user type *External*; app name, support email, logo, privacy policy URL (`docs/user-guide/privacy.md` on GitHub works). Scopes: `openid`, `email`, `.../auth/drive.appdata`.
4. **Credentials → Create credentials → OAuth client ID → Desktop app.** Copy the client ID and client secret.
5. While the app is in *Testing*, only listed test users can sign in (max. 100). Publishing it for everyone may require Google's verification review; `drive.appdata` is a narrow scope, but plan for the review before announcing the feature.

### Microsoft

1. <https://entra.microsoft.com/> → **App registrations → New registration.** Name *Keyloom*; supported account types *Accounts in any organizational directory and personal Microsoft accounts*.
2. **Authentication → Add a platform → Mobile and desktop applications**, custom redirect URI `http://127.0.0.1` (loopback; Microsoft ignores the port for loopback URIs). Set **Allow public client flows** to *Yes*. No client secret.
3. **API permissions → Microsoft Graph → Delegated:** `Files.ReadWrite.AppFolder`, `offline_access`, `openid`, `email`. No admin consent needed for personal accounts; some work tenants block user consent.
4. Copy the **Application (client) ID**.

### Putting them in a build

Put them in `Configuration/OAuthClients.local.plist`. Git ignores that file, and `Scripts/bundle-app.sh` merges it into the app's Info.plist:

```sh
L=Configuration/OAuthClients.local.plist
plutil -create xml1 "$L" && chmod 600 "$L"
plutil -replace KeyloomGoogleClientID     -string '…apps.googleusercontent.com' "$L"
plutil -replace KeyloomGoogleClientSecret -string '…' "$L"
plutil -replace KeyloomMicrosoftClientID  -string '…' "$L"
```

Empty or missing keys hide that provider. Never put the values in the tracked `Keyloom-Info.plist`: the repo is public. Google's "Desktop app" secret is not truly secret (it ships inside every app), but publishing it invites abuse of your client's quota. Forks register their own clients.

## Validation

Unit tests: `Scripts/test.sh --filter KeyloomCloudTests` (PKCE vector, authorize URL, code exchange, refresh and Microsoft refresh-token rotation, 401 retry, redirect parsing, a real loopback round trip, both transports against in-memory fakes).

Pending, with registered clients and two Macs (recorded in [testing.md](testing.md#validation-status)):

- Google and Microsoft sign-in in the browser, including *Cancel* and a closed tab (times out after 5 minutes).
- A first sync, a second Mac joining with the sync password, an edit on one Mac appearing on the other within about a minute.
- Live API behaviour the transports assume: Drive `appDataFolder` listing, multipart/resumable uploads and the `changes` feed; Graph path addressing under `approot`, upload sessions above 4 MiB and `delta?token=latest`.
- Microsoft redirect `http://127.0.0.1:<port>` accepted with the registered `http://127.0.0.1`.
- A revoked grant shows "Sign in again"; storage-full and rate-limit messages.

Assumptions the transports make that only the live APIs can confirm:

- **Google Drive:** `changes/startPageToken` is called without `spaces=appDataFolder` (the `changes` list has it); an expired page token answers 400, 404 or 410; the PUT finishing a resumable upload returns JSON with `id`; a PATCH to a deleted file answers 404 (the transport then recreates it). Every write uses a resumable session, so one extra request per write.
- **OneDrive:** `special/approot/delta?token=latest` is supported on the App Folder and reports changes in subfolders; `nextLink`/`deltaLink` stay on `graph.microsoft.com` (another host makes polling silently idle); `GET …:/content` answers 302 and the redirected download works even though URLSession forwards the `Authorization` header (if not, switch reads to the item's `@microsoft.graph.downloadUrl`); simple uploads are capped at 4 MiB here (newer docs may allow more); a failed upload session isn't cancelled (Graph expires it).
- **Polling** is tested by calling one poll directly; the 30-second timer itself hasn't run in a test.
