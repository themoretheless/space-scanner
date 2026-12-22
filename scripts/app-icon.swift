// Render the app-bar ring directly from vectors at every native macOS scale.
// Usage from the checkout root: swift scripts/app-icon.swift
import AppKit

let fm = FileManager.default
let temporary = fm.temporaryDirectory.appendingPathComponent(UUID().uuidString)
let iconset = temporary.appendingPathComponent("AppIcon.iconset")
try fm.createDirectory(at: iconset, withIntermediateDirectories: true)
defer { try? fm.removeItem(at: temporary) }

func color(_ rgb: Int, alpha: Double = 1) -> CGColor {
    func component(_ shift: Int) -> Double { Double((rgb >> shift) & 255) / 255 }
    return CGColor(srgbRed: component(16), green: component(8), blue: component(0), alpha: alpha)
}

func render(_ pixels: Int) -> Data {
    let space = CGColorSpace(name: CGColorSpace.sRGB)!
    let ctx = CGContext(data: nil, width: pixels, height: pixels, bitsPerComponent: 8,
                        bytesPerRow: 0, space: space, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
    let scale = CGFloat(pixels) / 1024
    ctx.scaleBy(x: scale, y: scale)
    let tile = CGPath(roundedRect: CGRect(x: 100, y: 100, width: 824, height: 824),
                      cornerWidth: 185, cornerHeight: 185, transform: nil)
    ctx.saveGState()
    ctx.setShadow(offset: CGSize(width: 0, height: -14 * scale), blur: 26 * scale, color: color(0x050b13, alpha: 0.4))
    ctx.addPath(tile)
    ctx.fillPath()
    ctx.restoreGState()
    func shade(_ colors: [Int], from: CGPoint, to: CGPoint) {
        let gradient = CGGradient(colorsSpace: space, colors: colors.map { color($0) } as CFArray, locations: nil)!
        ctx.drawLinearGradient(gradient, start: from, end: to, options: [.drawsBeforeStartLocation, .drawsAfterEndLocation])
    }
    ctx.addPath(tile)
    ctx.clip()
    shade([0x344054, 0x1B2332, 0x0C101B], from: CGPoint(x: 340, y: 930), to: CGPoint(x: 620, y: 100))
    ctx.addPath(tile)
    ctx.setStrokeColor(color(0xFFFFFF, alpha: 0.16))
    ctx.setLineWidth(6)
    ctx.strokePath()
    let center = CGPoint(x: 512, y: 512)
    // A small optical gap keeps the blue slice distinct even in Finder list view.
    let gap: CGFloat = pixels <= 32 ? 0.050 : 0.030
    let angle = CGFloat.pi * 40 / 180
    func arc(_ a: CGFloat, _ b: CGFloat, _ colors: [Int]) {
        ctx.saveGState()
        ctx.addArc(center: center, radius: 245, startAngle: a, endAngle: b, clockwise: false)
        ctx.setLineWidth(153)
        ctx.replacePathWithStrokedPath()
        ctx.clip()
        shade(colors, from: CGPoint(x: 510, y: 810), to: CGPoint(x: 410, y: 175))
        ctx.restoreGState()
    }
    arc(angle + gap, 2 * .pi - angle - gap, [0xFFE092, 0xFFBA45, 0xF18B25])
    arc(-angle + gap, angle - gap, [0xA9E7FF, 0x6AA9FF, 0x3284DE])
    let image = NSBitmapImageRep(cgImage: ctx.makeImage()!)
    return image.representation(using: .png, properties: [:])!
}

for points in [16, 32, 128, 256, 512] {
    for density in 1...2 {
        let suffix = density == 1 ? "" : "@2x"
        let file = iconset.appendingPathComponent("icon_\(points)x\(points)\(suffix).png")
        try render(points * density).write(to: file)
    }
}
let output = temporary.appendingPathComponent("AppIcon.icns")
let tool = Process()
tool.executableURL = URL(fileURLWithPath: "/usr/bin/iconutil")
tool.arguments = ["-c", "icns", iconset.path, "-o", output.path]
try tool.run()
tool.waitUntilExit()
guard tool.terminationStatus == 0 else { exit(tool.terminationStatus) }
try Data(contentsOf: output).write(to: URL(fileURLWithPath: "crates/space-app/assets/AppIcon.icns"), options: .atomic)
