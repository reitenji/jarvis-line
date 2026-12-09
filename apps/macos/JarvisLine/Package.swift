// swift-tools-version: 5.9
import PackageDescription

let package = Package(
    name: "JarvisLine",
    platforms: [
        .macOS(.v13),
    ],
    products: [
        .executable(name: "JarvisLine", targets: ["JarvisLine"]),
        .executable(name: "jarvis-play", targets: ["JarvisAudio"]),
    ],
    targets: [
        .executableTarget(
            name: "JarvisLine",
            path: "Sources"
        ),
        .executableTarget(name: "JarvisAudio", path: "Audio"),
        .testTarget(
            name: "JarvisLineTests",
            dependencies: ["JarvisLine"],
            path: "Tests/JarvisLineTests"
        ),
    ]
)
