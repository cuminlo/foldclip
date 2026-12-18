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
        .executable(
            name: "FoldclipPerf",
            targets: ["FoldclipPerf"]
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
        .target(
            name: "FoldclipPerformanceSupport",
            dependencies: ["FoldclipCoreBridge"],
            path: "Sources/FoldclipPerformanceSupport"
        ),
        .executableTarget(
            name: "FoldclipPerf",
            dependencies: ["FoldclipPerformanceSupport"],
            path: "Sources/FoldclipPerf"
        ),
        .testTarget(
            name: "FoldclipPerformanceTests",
            dependencies: ["FoldclipCoreBridge", "FoldclipPerformanceSupport"],
            path: "Tests/FoldclipPerformanceTests"
        ),
    ]
)
