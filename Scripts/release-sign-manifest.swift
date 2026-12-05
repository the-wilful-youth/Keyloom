#!/usr/bin/env swift
// Maintainer tool for Keyloom's signed update manifest (Ed25519 via CryptoKit; no dependencies).
//   swift Scripts/release-sign-manifest.swift --generate-key OUT_DIR
//       writes OUT_DIR/update-private-key.b64 (0600) and OUT_DIR/update-public-key.b64. Refuses paths inside the repo.
//   swift Scripts/release-sign-manifest.swift --key PRIVATE_KEY --manifest MANIFEST.json
//       writes MANIFEST.json.sig (base64 detached signature over the exact file bytes) and verifies it.
// Copy the public key into Packaging/update-public-key.txt. Keep the private key offline; never commit it.
import CryptoKit
import Foundation

func fail(_ msg: String) -> Never { FileHandle.standardError.write(Data("error: \(msg)\n".utf8)); exit(1) }
let args = Array(CommandLine.arguments.dropFirst())
func value(_ flag: String) -> String? { args.firstIndex(of: flag).flatMap { args.indices.contains($0 + 1) ? args[$0 + 1] : nil } }
let fm = FileManager.default

if let dir = value("--generate-key") {
    let out = URL(fileURLWithPath: dir).standardizedFileURL.resolvingSymlinksInPath()
    let repo = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
        .standardizedFileURL.resolvingSymlinksInPath()
    if (out.path + "/").hasPrefix(repo.path + "/") { fail("refusing to write a private key inside the repository (\(repo.path))") }
    let priv = out.appendingPathComponent("update-private-key.b64")
    if fm.fileExists(atPath: priv.path) { fail("\(priv.path) exists; refusing to overwrite a release key") }
    try fm.createDirectory(at: out, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
    let key = Curve25519.Signing.PrivateKey()
    // Create with 0600 from the start so the key is never briefly world-readable.
    guard fm.createFile(atPath: priv.path, contents: Data(key.rawRepresentation.base64EncodedString().utf8),
                        attributes: [.posixPermissions: 0o600]) else { fail("cannot write \(priv.path)") }
    let pubText = key.publicKey.rawRepresentation.base64EncodedString()
    try Data((pubText + "\n").utf8).write(to: out.appendingPathComponent("update-public-key.b64"))
    print("private key: \(priv.path) (0600, keep offline, never commit)")
    print("public key:  \(pubText)")
    print("put the public key line into Packaging/update-public-key.txt in place of PLACEHOLDER")
} else if let keyPath = value("--key"), let manifestPath = value("--manifest") {
    let mode = (try fm.attributesOfItem(atPath: keyPath)[.posixPermissions] as? NSNumber)?.intValue ?? 0
    if mode & 0o077 != 0 { fail("\(keyPath) is accessible by group/others (mode \(String(mode, radix: 8))); chmod 600 it") }
    guard let raw = Data(base64Encoded: try String(contentsOfFile: keyPath, encoding: .utf8)
                            .trimmingCharacters(in: .whitespacesAndNewlines)),
          let key = try? Curve25519.Signing.PrivateKey(rawRepresentation: raw) else { fail("invalid private key file") }
    let data = try Data(contentsOf: URL(fileURLWithPath: manifestPath))
    // Catch obvious mistakes before signing; the app re-validates everything after verifying the signature.
    guard let obj = try JSONSerialization.jsonObject(with: data) as? [String: Any] else { fail("manifest is not a JSON object") }
    let required = ["version", "build", "minimumSystemVersion", "url", "sha256", "size", "releaseNotes", "publishedAt"]
    let missing = required.filter { obj[$0] == nil }
    if !missing.isEmpty { fail("manifest missing keys: \(missing.joined(separator: ", "))") }
    guard (obj["url"] as? String)?.hasPrefix("https://") == true else { fail("url must be https") }
    guard let sha = obj["sha256"] as? String, sha.count == 64, sha.allSatisfy(\.isHexDigit) else { fail("sha256 must be 64 hex chars") }
    let sig = try key.signature(for: data)
    guard key.publicKey.isValidSignature(sig, for: data) else { fail("self-verification failed") }
    let sigPath = manifestPath + ".sig"
    try Data((sig.base64EncodedString() + "\n").utf8).write(to: URL(fileURLWithPath: sigPath))
    print(sigPath)
    print("public key: \(key.publicKey.rawRepresentation.base64EncodedString())  (must match Packaging/update-public-key.txt)")
} else {
    fail("usage: release-sign-manifest.swift --generate-key OUT_DIR | --key PRIVATE_KEY --manifest MANIFEST.json")
}
