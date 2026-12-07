#!/usr/bin/env swift
// Maintainer tool for Keyloom's signed update manifest (Ed25519 via CryptoKit; no dependencies). docs/development/updates.md.
// This is Keyloom's own update signing, NOT Apple code signing or notarisation.
//   swift Scripts/release-sign-manifest.swift --generate-key OUT_DIR
//       creates OUT_DIR (0700) with keyloom-update-private-key.b64 (0600) and keyloom-update-public-key.b64.
//       Refuses OUT_DIR inside any git work tree. Prints only the public key and the paths.
//   swift Scripts/release-sign-manifest.swift --key PRIVATE_KEY --manifest MANIFEST.json
//       writes MANIFEST.json.sig (base64 detached signature over the exact file bytes) and verifies it.
// Never prints, logs or copies private key material; error messages name paths, never contents.
import CryptoKit
import Foundation

func fail(_ msg: String) -> Never { FileHandle.standardError.write(Data("error: \(msg)\n".utf8)); exit(1) }
let args = Array(CommandLine.arguments.dropFirst())
func value(_ flag: String) -> String? { args.firstIndex(of: flag).flatMap { args.indices.contains($0 + 1) ? args[$0 + 1] : nil } }
let fm = FileManager.default

/// realpath of the deepest existing ancestor + the not-yet-existing remainder (no "..": refused).
func resolve(_ path: String) -> URL {
    let url = URL(fileURLWithPath: path).standardizedFileURL
    if url.pathComponents.contains("..") { fail("path must not contain '..': \(path)") }
    var existing = url, rest: [String] = []
    while !fm.fileExists(atPath: existing.path) { rest.insert(existing.lastPathComponent, at: 0); existing.deleteLastPathComponent() }
    guard let real = realpath(existing.path, nil) else { fail("cannot resolve \(existing.path)") }
    defer { free(real) }
    return rest.reduce(URL(fileURLWithPath: String(cString: real))) { $0.appendingPathComponent($1) }
}

/// Refuses any location inside a git work tree (this repo or any other): a key there is one `git add -A` from leaking.
func refuseGitWorkTree(_ url: URL, what: String) {
    let repo = resolve(URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent().path)
    if (url.path + "/").hasPrefix(repo.path + "/") { fail("refusing to put \(what) inside the Keyloom repository (\(repo.path))") }
    var dir = url
    while dir.path != "/" {
        if fm.fileExists(atPath: dir.appendingPathComponent(".git").path) { fail("refusing to put \(what) inside a git work tree (\(dir.path))") }
        dir.deleteLastPathComponent()
    }
    // Also catches GIT_DIR/GIT_WORK_TREE setups without a .git entry. Read-only; a missing git binary is fine.
    var probe = url
    while !fm.fileExists(atPath: probe.path) { probe.deleteLastPathComponent() }
    let git = Process()
    git.executableURL = URL(fileURLWithPath: "/usr/bin/git")
    git.arguments = ["-C", probe.path, "rev-parse", "--is-inside-work-tree"]
    git.standardOutput = Pipe(); git.standardError = FileHandle.nullDevice
    if (try? git.run()) != nil {
        git.waitUntilExit()
        let out = (git.standardOutput as! Pipe).fileHandleForReading.readDataToEndOfFile()
        if git.terminationStatus == 0, String(decoding: out, as: UTF8.self).hasPrefix("true") {
            fail("refusing to put \(what) inside a git work tree (git rev-parse at \(probe.path))")
        }
    }
}

/// Exclusive, no-follow create with an explicit mode (fchmod: independent of umask), then fsync.
func createExclusive(_ url: URL, _ contents: Data, mode: mode_t) {
    let fd = open(url.path, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW | O_CLOEXEC, 0o600)
    guard fd >= 0 else { fail("cannot create \(url.path) (\(String(cString: strerror(errno)))); refusing to overwrite") }
    defer { close(fd) }
    guard fchmod(fd, mode) == 0 else { fail("cannot set mode on \(url.path)") }
    let written = contents.withUnsafeBytes { write(fd, $0.baseAddress, $0.count) }
    guard written == contents.count, fsync(fd) == 0 else { fail("cannot write \(url.path)") }
}

if let dir = value("--generate-key") {
    let out = resolve(dir)
    refuseGitWorkTree(out, what: "a private key")
    var st = stat()
    if lstat(out.path, &st) == 0 {
        guard st.st_mode & S_IFMT == S_IFDIR else { fail("\(out.path) is not a directory") }
        guard st.st_uid == getuid() else { fail("\(out.path) is not owned by you") }
        guard st.st_mode & 0o077 == 0 else {
            fail("\(out.path) is accessible by group/others (mode \(String(st.st_mode & 0o777, radix: 8))); chmod 700 it or use a new directory")
        }
    } else {
        try fm.createDirectory(at: out.deletingLastPathComponent(), withIntermediateDirectories: true)
        guard mkdir(out.path, 0o700) == 0, chmod(out.path, 0o700) == 0 else { fail("cannot create \(out.path)") }
    }
    let priv = out.appendingPathComponent("keyloom-update-private-key.b64")
    let pub = out.appendingPathComponent("keyloom-update-public-key.b64")
    for f in [priv, pub, out.appendingPathComponent("update-private-key.b64")] where fm.fileExists(atPath: f.path) {
        fail("\(f.path) exists; refusing to overwrite a release key")
    }
    let key = Curve25519.Signing.PrivateKey() // CryptoKit draws from the system CSPRNG
    let pubText = key.publicKey.rawRepresentation.base64EncodedString()
    createExclusive(priv, Data(key.rawRepresentation.base64EncodedString().utf8), mode: 0o600)
    createExclusive(pub, Data((pubText + "\n").utf8), mode: 0o644)
    print("private key: \(priv.path) (mode 0600; keep offline, back up twice, never commit)")
    print("public key file: \(pub.path)")
    print("public key: \(pubText)")
    print("next: replace PLACEHOLDER in Packaging/update-public-key.txt with the public key line")
} else if let keyPath = value("--key"), let manifestPath = value("--manifest") {
    refuseGitWorkTree(resolve(keyPath), what: "the private key")
    let keyURL = URL(fileURLWithPath: keyPath)
    let fd = open(keyURL.path, O_RDONLY | O_NOFOLLOW | O_CLOEXEC) // a symlinked key file is refused
    guard fd >= 0 else { fail("cannot open \(keyURL.path)") }
    var st = stat()
    guard fstat(fd, &st) == 0, st.st_mode & S_IFMT == S_IFREG else { fail("\(keyURL.path) is not a regular file") }
    guard st.st_uid == getuid() else { fail("\(keyURL.path) is not owned by you") }
    if st.st_mode & 0o077 != 0 { fail("\(keyURL.path) is accessible by group/others (mode \(String(st.st_mode & 0o777, radix: 8))); chmod 600 it") }
    let keyData = FileHandle(fileDescriptor: fd, closeOnDealloc: true).readDataToEndOfFile()
    guard let raw = Data(base64Encoded: String(decoding: keyData, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines)),
          let key = try? Curve25519.Signing.PrivateKey(rawRepresentation: raw) else { fail("\(keyURL.path) is not a valid private key file") }
    let data = try Data(contentsOf: URL(fileURLWithPath: manifestPath))
    // Catch obvious mistakes before signing; the app re-validates everything after verifying the signature.
    guard let obj = try JSONSerialization.jsonObject(with: data) as? [String: Any] else { fail("manifest is not a JSON object") }
    let required = ["version", "build", "minimumSystemVersion", "url", "sha256", "size", "releaseNotes", "publishedAt"]
    let missing = required.filter { obj[$0] == nil }
    if !missing.isEmpty { fail("manifest missing keys: \(missing.joined(separator: ", "))") }
    guard (obj["url"] as? String)?.hasPrefix("https://") == true else { fail("url must be https") }
    guard let sha = obj["sha256"] as? String, sha.utf8.count == 64, sha.allSatisfy({ $0.isASCII && $0.isHexDigit }) else {
        fail("sha256 must be 64 hex chars")
    }
    guard let size = obj["size"] as? Int, size > 0 else { fail("size must be a positive integer") }
    let iso = ISO8601DateFormatter()
    guard let published = (obj["publishedAt"] as? String).flatMap(iso.date(from:)) else { fail("publishedAt must be ISO 8601 (e.g. 2027-01-15T12:00:00Z)") }
    if published > Date().addingTimeInterval(86_400) { fail("publishedAt is in the future; it would block later manifests") }
    if let e = obj["expiresAt"] {
        guard let expires = (e as? String).flatMap(iso.date(from:)), expires > published, expires > Date() else {
            fail("expiresAt must be ISO 8601, after publishedAt and in the future")
        }
    }
    let sig = try key.signature(for: data)
    guard key.publicKey.isValidSignature(sig, for: data) else { fail("self-verification failed") }
    let sigPath = manifestPath + ".sig"
    try Data((sig.base64EncodedString() + "\n").utf8).write(to: URL(fileURLWithPath: sigPath))
    print(sigPath)
    print("public key: \(key.publicKey.rawRepresentation.base64EncodedString())  (must match Packaging/update-public-key.txt)")
} else {
    fail("usage: release-sign-manifest.swift --generate-key OUT_DIR | --key PRIVATE_KEY --manifest MANIFEST.json")
}
