#!/usr/bin/env swift
// Build-time generator for the DMG window background. Usage: swift Scripts/make-dmg-background.swift [OUT]
// (default: Packaging/dmg-background.tiff). A 640×400-pt TIFF with 1x and 2x representations; package-dist.sh
// sizes the Finder window to it and places Keyloom.app at (160,190) and Applications at (480,190), top-left origin.
// Keep those positions in sync with the osascript block in Scripts/package-dist.sh.
import AppKit
import CoreGraphics
import ImageIO
import UniformTypeIdentifiers

let out = URL(fileURLWithPath: CommandLine.arguments.dropFirst().first ?? "Packaging/dmg-background.tiff")
let W: CGFloat = 640, H: CGFloat = 400

func rgb(_ hex: UInt32, _ a: CGFloat = 1) -> CGColor {
    CGColor(srgbRed: CGFloat(hex >> 16 & 0xFF) / 255, green: CGFloat(hex >> 8 & 0xFF) / 255,
            blue: CGFloat(hex & 0xFF) / 255, alpha: a)
}

func polygon(_ c: CGContext, _ pts: [(CGFloat, CGFloat)], _ color: CGColor) {
    c.move(to: CGPoint(x: pts[0].0, y: pts[0].1))
    for p in pts.dropFirst() { c.addLine(to: CGPoint(x: p.0, y: p.1)) }
    c.closePath(); c.setFillColor(color); c.fillPath()
}

/// Draws in points, origin bottom-left (Finder's icon positions are top-left, hence the H - y below).
func draw(_ c: CGContext) {
    // App-icon palette: navy base with two diagonal bands.
    c.setFillColor(rgb(0x232A3D)); c.fill(CGRect(x: 0, y: 0, width: W, height: H))
    polygon(c, [(0, 270), (W, 140), (W, 0), (0, 0)], rgb(0x2C3550))
    polygon(c, [(0, 70), (W, 130), (W, 0), (0, 0)], rgb(0x1E2436))

    // Light tiles behind each icon so Finder's dark label text stays readable on the navy background.
    c.setFillColor(rgb(0xF5F3EE))
    for x: CGFloat in [160, 480] {
        let tile = CGRect(x: x - 92, y: H - 290, width: 184, height: 190)
        c.addPath(CGPath(roundedRect: tile, cornerWidth: 32, cornerHeight: 32, transform: nil))
    }
    c.fillPath()

    // Arrow from the app to Applications.
    let y = H - 190
    c.setStrokeColor(rgb(0xF5F3EE, 0.85)); c.setLineWidth(6); c.setLineCap(.round); c.setLineJoin(.round)
    c.move(to: CGPoint(x: 284, y: y)); c.addLine(to: CGPoint(x: 352, y: y))
    c.move(to: CGPoint(x: 334, y: y + 16)); c.addLine(to: CGPoint(x: 354, y: y)); c.addLine(to: CGPoint(x: 334, y: y - 16))
    c.strokePath()
}

func render(scale: CGFloat) -> CGImage {
    let c = CGContext(data: nil, width: Int(W * scale), height: Int(H * scale), bitsPerComponent: 8, bytesPerRow: 0,
                      space: CGColorSpace(name: CGColorSpace.sRGB)!,
                      bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
    c.scaleBy(x: scale, y: scale)
    draw(c)
    return c.makeImage()!
}

try FileManager.default.createDirectory(at: out.deletingLastPathComponent(), withIntermediateDirectories: true)
guard let dest = CGImageDestinationCreateWithURL(out as CFURL, UTType.tiff.identifier as CFString, 2, nil)
else { throw CocoaError(.fileWriteUnknown) }
// The DPI makes both representations 640×400 pt, so Finder picks the sharp one on Retina displays.
for scale: CGFloat in [1, 2] {
    let dpi = 72 * scale
    CGImageDestinationAddImage(dest, render(scale: scale),
                               [kCGImagePropertyDPIWidth: dpi, kCGImagePropertyDPIHeight: dpi,
                                kCGImagePropertyTIFFDictionary: [kCGImagePropertyTIFFCompression: 5]] as CFDictionary) // 5 = LZW
}
guard CGImageDestinationFinalize(dest) else { throw CocoaError(.fileWriteUnknown) }

// Self-check: the file decodes as 640×400 pt with a 2x representation.
let img = NSImage(contentsOf: out)
precondition(img?.size == NSSize(width: W, height: H), "background is not \(Int(W))×\(Int(H)) pt")
precondition(img?.representations.contains { $0.pixelsWide == Int(W * 2) } == true, "background lacks the 2x representation")
print(out.path)
