// swift-tools-version: 6.0
// Phonestra for macOS (D-018): a Swift package, assembled into Phonestra.app by build-app.sh.
//
// Targets
// - PhonestraKit: everything that needs no window (stream source protocol, the file source,
//   parameter-set/sample-buffer helpers, presets, window geometry, logging). Unit-tested.
// - Phonestra: the AppKit app.
// - PhonestraBindings + PhonestraFFI: the Rust core through UniFFI (D-019). Optional, see below.
import Foundation
import PackageDescription

// MARK: - Optional core bindings (the integration seam)
//
// scripts/build-ffi.sh produces build/ffi/swift/phonestra_ffi.swift (uniffi-bindgen's Swift file)
// and build/ffi/PhonestraFFI.xcframework, made with
//   xcodebuild -create-xcframework -library libphonestra_ffi.a -headers <dir> -output …
// where <dir> holds phonestra_ffiFFI.h and uniffi-bindgen's phonestra_ffiFFI.modulemap renamed
// to module.modulemap (SwiftPM only finds that name; it defines the C module `phonestra_ffiFFI`
// that the generated Swift imports). SwiftPM only accepts target paths inside the package, so
// build-app.sh copies both to (gitignored):
//   apps/macos/Generated/PhonestraBindings/phonestra_ffi.swift
//   apps/macos/Generated/PhonestraFFI.xcframework
// PHONESTRA_CORE=1 / 0 forces the choice (build-app.sh always sets it, which also keys SwiftPM's
// manifest cache). Unset, the core is linked when both copies exist (Xcode, plain `swift build`).
let generated = Context.packageDirectory + "/Generated"
let bindingsPresent =
    FileManager.default.fileExists(atPath: generated + "/PhonestraBindings/phonestra_ffi.swift")
    && FileManager.default.fileExists(atPath: generated + "/PhonestraFFI.xcframework")
let withCore: Bool =
    switch Context.environment["PHONESTRA_CORE"] {
    case "1"?: true
    case "0"?: false
    default: bindingsPresent
    }

var targets: [Target] = [
    .target(name: "PhonestraKit", path: "Sources/PhonestraKit"),
    .executableTarget(
        name: "Phonestra",
        dependencies: ["PhonestraKit"] + (withCore ? ["PhonestraBindings"] : []),
        path: "Sources/Phonestra",
        // CoreStreamSource.swift compiles only with this flag (a module-existence check like
        // canImport could see a stale module left in .build by an earlier core build).
        swiftSettings: withCore ? [.define("PHONESTRA_CORE")] : []
    ),
    .testTarget(name: "PhonestraKitTests", dependencies: ["PhonestraKit"], path: "Tests/PhonestraKitTests"),
]

if withCore {
    targets += [
        .binaryTarget(name: "PhonestraFFI", path: "Generated/PhonestraFFI.xcframework"),
        .target(
            name: "PhonestraBindings",
            dependencies: ["PhonestraFFI"],
            path: "Generated/PhonestraBindings",
            // What `cargo rustc -- --print native-static-libs` lists beyond libSystem/libc/libm
            // (checked against the phonestra-ffi staticlib, Rust 1.100).
            linkerSettings: [.linkedLibrary("iconv")]
        ),
    ]
}

let package = Package(
    name: "Phonestra",
    platforms: [.macOS(.v14)],
    products: [.executable(name: "Phonestra", targets: ["Phonestra"])],
    targets: targets,
    // Swift 5 mode: the UniFFI-generated file and AppKit delegate code would otherwise need a
    // round of strict-concurrency annotations that buys nothing in Phase 1.
    swiftLanguageModes: [.v5]
)
