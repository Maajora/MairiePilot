// Draws the app icons from the Ofloz logo mark.
//   swift packaging/make-icons.swift <logo-mark.png> <output folder>
// Produces icon-macos.png (rounded tile with the margin macOS icons have)
// and icon.png (the same tile edge to edge, for Windows and Linux).
import AppKit

let args = CommandLine.arguments
guard args.count == 3, let mark = NSImage(contentsOfFile: args[1]) else {
    print("usage: make-icons.swift <logo-mark.png> <output folder>")
    exit(1)
}

func render(canvas: CGFloat, tile: CGFloat, to path: String) {
    let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: Int(canvas), pixelsHigh: Int(canvas), bitsPerSample: 8,
                               samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    let rect = NSRect(x: (canvas - tile) / 2, y: (canvas - tile) / 2, width: tile, height: tile)
    // Corner radius in the proportion macOS uses for app icons.
    let shape = NSBezierPath(roundedRect: rect, xRadius: tile * 0.2237, yRadius: tile * 0.2237)
    shape.addClip()
    NSGradient(starting: NSColor(white: 0.13, alpha: 1), ending: NSColor(white: 0.0, alpha: 1))!.draw(in: rect, angle: -90)
    let side = tile * 0.64
    let width = side * mark.size.width / mark.size.height
    mark.draw(in: NSRect(x: rect.midX - width / 2, y: rect.midY - side / 2, width: width, height: side))
    NSGraphicsContext.restoreGraphicsState()
    try! rep.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: path))
}

render(canvas: 1024, tile: 824, to: args[2] + "/icon-macos.png")
render(canvas: 512, tile: 512, to: args[2] + "/icon.png")
