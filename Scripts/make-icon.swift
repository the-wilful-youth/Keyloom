#!/usr/bin/env swift
// Build-time generator for Keyloom's icons. Usage: swift Scripts/make-icon.swift [OUT_DIR]   (default: Resources)
// Writes AppIcon.icns (via iconutil) and MenuBarIconTemplate.pdf (vector, monochrome; the "Template" suffix makes
// NSImage(named:) treat it as a template image so it follows the menu bar's light/dark appearance).
// Geometry is defined on Apple's 1024-pt macOS icon grid; see docs/DISTRIBUTION.md for the rationale.
import AppKit
import CoreGraphics
import ImageIO
import UniformTypeIdentifiers

let outDir = URL(fileURLWithPath: CommandLine.arguments.dropFirst().first ?? "Resources", isDirectory: true)

func rgb(_ hex: UInt32, _ a: CGFloat = 1) -> CGColor {
    CGColor(srgbRed: CGFloat(hex >> 16 & 0xFF) / 255, green: CGFloat(hex >> 8 & 0xFF) / 255,
            blue: CGFloat(hex & 0xFF) / 255, alpha: a)
}

func rounded(_ r: CGRect, _ radius: CGFloat) -> CGPath {
    CGPath(roundedRect: r, cornerWidth: radius, cornerHeight: radius, transform: nil)
}

/// Draws the app icon into a 1024×1024 coordinate space (origin bottom-left).
func drawAppIcon(_ c: CGContext, pixelSize: Int) {
    // macOS grid: 824-pt tile centred on the canvas, ~185-pt corner radius, soft drop shadow below.
    let tile = CGRect(x: 100, y: 100, width: 824, height: 824)
    c.saveGState()
    c.setShadow(offset: CGSize(width: 0, height: -10), blur: 28, color: rgb(0x000000, 0.30))
    c.addPath(rounded(tile, 185)); c.setFillColor(rgb(0x232A3D)); c.fillPath()
    c.restoreGState()

    // Barely-there top-to-bottom tone shift so the tile reads as a surface, not a flat swatch.
    c.saveGState()
    c.addPath(rounded(tile, 185)); c.clip()
    let bg = CGGradient(colorsSpace: CGColorSpace(name: CGColorSpace.sRGB),
                        colors: [rgb(0x2C3550), rgb(0x1E2436)] as CFArray, locations: [0, 1])!
    c.drawLinearGradient(bg, start: CGPoint(x: 512, y: 924), end: CGPoint(x: 512, y: 100), options: [])
    c.restoreGState()

    // Keycap: a darker skirt with the lighter top face lifted above it.
    let skirt = CGRect(x: 232, y: 222, width: 560, height: 560)
    let face = CGRect(x: 262, y: 286, width: 500, height: 470)
    c.addPath(rounded(skirt, 112)); c.setFillColor(rgb(0xC9C4B8)); c.fillPath()
    c.addPath(rounded(face, 92)); c.setFillColor(rgb(0xF5F3EE)); c.fillPath()

    // Text cursor (I-beam) in the accent colour: where the expansion is inserted.
    let accent = rgb(0x3D6BF2)
    c.setFillColor(accent)
    let stemX: CGFloat = 372, top: CGFloat = 660, bottom: CGFloat = 382
    c.addPath(rounded(CGRect(x: stemX - 14, y: bottom, width: 28, height: top - bottom), 14))
    c.addPath(rounded(CGRect(x: stemX - 52, y: top - 28, width: 104, height: 28), 14))
    c.addPath(rounded(CGRect(x: stemX - 52, y: bottom, width: 104, height: 28), 14))
    c.fillPath()

    // Expanded text: three lines growing out of the cursor. Dropped at tiny sizes where they'd turn to mush.
    guard pixelSize > 32 else { return }
    c.setFillColor(rgb(0x2C3550, 0.85))
    for (i, w) in [CGFloat(270), 210, 150].enumerated() {
        let y = 598 - CGFloat(i) * 92
        c.addPath(rounded(CGRect(x: 448, y: y, width: w, height: 34), 17))
    }
    c.fillPath()
}

/// Menu bar glyph on an 18×18-pt canvas: keycap outline + I-beam, pure black with alpha (template).
func drawMenuBarIcon(_ c: CGContext) {
    c.setStrokeColor(rgb(0x000000)); c.setFillColor(rgb(0x000000))
    c.setLineWidth(1.5)
    c.addPath(rounded(CGRect(x: 1.75, y: 1.75, width: 14.5, height: 14.5), 3.5)); c.strokePath()
    c.addPath(rounded(CGRect(x: 6.25, y: 4.5, width: 1.5, height: 9), 0.75))
    c.addPath(rounded(CGRect(x: 4.75, y: 12, width: 4.5, height: 1.5), 0.75))
    c.addPath(rounded(CGRect(x: 4.75, y: 4.5, width: 4.5, height: 1.5), 0.75))
    c.addPath(rounded(CGRect(x: 9.5, y: 9.5, width: 4, height: 1.5), 0.75))
    c.addPath(rounded(CGRect(x: 9.5, y: 6.5, width: 2.75, height: 1.5), 0.75))
    c.fillPath()
}

func writePNG(pixels: Int, to url: URL) throws {
    let c = CGContext(data: nil, width: pixels, height: pixels, bitsPerComponent: 8, bytesPerRow: 0,
                      space: CGColorSpace(name: CGColorSpace.sRGB)!,
                      bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
    c.interpolationQuality = .high
    c.scaleBy(x: CGFloat(pixels) / 1024, y: CGFloat(pixels) / 1024)
    drawAppIcon(c, pixelSize: pixels)
    guard let dest = CGImageDestinationCreateWithURL(url as CFURL, UTType.png.identifier as CFString, 1, nil)
    else { throw CocoaError(.fileWriteUnknown) }
    CGImageDestinationAddImage(dest, c.makeImage()!, nil)
    guard CGImageDestinationFinalize(dest) else { throw CocoaError(.fileWriteUnknown) }
}

let fm = FileManager.default
try fm.createDirectory(at: outDir, withIntermediateDirectories: true)
let iconset = fm.temporaryDirectory.appendingPathComponent("Keyloom-\(getpid()).iconset", isDirectory: true)
try? fm.removeItem(at: iconset)
try fm.createDirectory(at: iconset, withIntermediateDirectories: true)
for pt in [16, 32, 128, 256, 512] {
    try writePNG(pixels: pt, to: iconset.appendingPathComponent("icon_\(pt)x\(pt).png"))
    try writePNG(pixels: pt * 2, to: iconset.appendingPathComponent("icon_\(pt)x\(pt)@2x.png"))
}
let icns = outDir.appendingPathComponent("AppIcon.icns")
let iconutil = Process()
iconutil.executableURL = URL(fileURLWithPath: "/usr/bin/iconutil")
iconutil.arguments = ["-c", "icns", iconset.path, "-o", icns.path]
try iconutil.run(); iconutil.waitUntilExit()
guard iconutil.terminationStatus == 0 else { fatalError("iconutil failed (\(iconutil.terminationStatus))") }
try fm.removeItem(at: iconset)

let pdf = outDir.appendingPathComponent("MenuBarIconTemplate.pdf")
var box = CGRect(x: 0, y: 0, width: 18, height: 18)
let pc = CGContext(pdf as CFURL, mediaBox: &box, nil)!
pc.beginPDFPage(nil); drawMenuBarIcon(pc); pc.endPDFPage(); pc.closePDF()

// Self-check: both files exist and the icns decodes at its largest size.
let rep = NSImage(contentsOf: icns)?.representations.map { $0.pixelsWide }.max() ?? 0
precondition(rep >= 1024, "AppIcon.icns is missing the 1024-px representation")
precondition(NSImage(contentsOf: pdf) != nil, "MenuBarIconTemplate.pdf does not decode")
print(icns.path); print(pdf.path)
