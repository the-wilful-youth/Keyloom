#!/usr/bin/env swift
// Build-time generator for Keyloom's own expansion chime. Usage: swift Scripts/make-expansion-chime.swift [OUT]
// (default: Resources/ExpansionChime.wav). Deterministic: the same code always writes the same bytes.
// Two short rising tones a major third apart (F♯6, then A♯6 60 ms later): a soft tap, then a sweet ring. Each is a pure
// fundamental with faint, faster-fading harmonics (no inharmonic partials: no metallic edge), an 8 ms attack and an
// exponential decay; about 0.38 s, peak -10 dBFS. 16-bit mono PCM WAV, which AudioServices plays.
// The agent plays it after each expansion when Settings → Expansion → "Play sound after expansion" is on.
import Foundation

let out = URL(fileURLWithPath: CommandLine.arguments.dropFirst().first ?? "Resources/ExpansionChime.wav")
let rate = 44_100.0, length = 0.38, peak = 0.316 // -10 dBFS

/// (frequency ratio, amplitude, decay divisor): harmonics only, quieter and shorter-lived than the fundamental.
let partials: [(ratio: Double, amp: Double, decay: Double)] = [(1, 1, 1), (2, 0.1, 2), (3, 0.03, 3)]
/// (start s, frequency Hz, decay time constant s, level).
let notes: [(start: Double, freq: Double, tau: Double, level: Double)] = [(0, 1479.98, 0.05, 0.7), (0.06, 1864.66, 0.11, 1)]

var samples = [Double](repeating: 0, count: Int(rate * length))
for note in notes {
    for i in Int(note.start * rate)..<samples.count {
        let t = Double(i) / rate - note.start
        let attack = min(1, t / 0.008)
        for p in partials {
            samples[i] += note.level * p.amp * attack * exp(-t * p.decay / note.tau) * sin(2 * .pi * note.freq * p.ratio * t)
        }
    }
}
let fade = Int(0.02 * rate) // the last 20 ms go to exact silence
for k in 0..<fade { samples[samples.count - 1 - k] *= Double(k) / Double(fade) }
let scale = peak / (samples.map(abs).max() ?? 1)
let pcm = samples.map { Int16(($0 * scale * Double(Int16.max)).rounded()) }

var data = Data()
func put<T: FixedWidthInteger>(_ v: T) { withUnsafeBytes(of: v.littleEndian) { data.append(contentsOf: $0) } }
let byteCount = UInt32(pcm.count * 2)
data.append(contentsOf: Array("RIFF".utf8)); put(36 + byteCount); data.append(contentsOf: Array("WAVE".utf8))
data.append(contentsOf: Array("fmt ".utf8)); put(UInt32(16)); put(UInt16(1)); put(UInt16(1)) // PCM, mono
put(UInt32(rate)); put(UInt32(rate) * 2); put(UInt16(2)); put(UInt16(16))                     // byte rate, align, bits
data.append(contentsOf: Array("data".utf8)); put(byteCount)
for s in pcm { put(s) }
try data.write(to: out)
print("wrote \(out.path): \(pcm.count) samples, \(String(format: "%.2f", length)) s")
