// swift-tools-version: 5.10

import PackageDescription

let package = Package(
    name: "Foldclip",
    platforms: [
        .macOS(.v14),
    ],
    products: [
        .library(
            name: "FoldclipCoreBridge",
            targets: ["FoldclipCoreBridge"]
        ),
        .executable(
            name: "FoldclipApp",
            targets: ["FoldclipApp"]
        ),
    ],
    targets: [
        .binaryTarget(
            name: "FoldclipFFI",
            path: "Vendor/FoldclipFFI.xcframework"
        ),
        .target(
            name: "FoldclipCoreBridge",
            dependencies: ["FoldclipFFI"],
            path: "Sources/FoldclipCoreBridge",
            linkerSettings: [
                .linkedFramework("CoreServices"),
                .linkedFramework("CoreFoundation"),
                .linkedFramework("Security"),
            ]
        ),
        .executableTarget(
            name: "FoldclipApp",
            dependencies: ["FoldclipCoreBridge"],
            path: "Sources/FoldclipApp"
        ),
        .testTarget(
            name: "FoldclipCoreBridgeTests",
            dependencies: ["FoldclipCoreBridge"],
            path: "Tests/FoldclipCoreBridgeTests"
        ),
    ]
)
