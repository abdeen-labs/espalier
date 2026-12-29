// swift-tools-version: 6.4

import PackageDescription

/// Settings shared by every target.
let common: [SwiftSetting] = [
    .enableUpcomingFeature("MemberImportVisibility"),
    .enableUpcomingFeature("InferIsolatedConformances"),
]

/// The app-facing layers opt into approachable concurrency: nonisolated async
/// functions run on the caller's actor unless marked `@concurrent`.
///
/// The library layers (EspalierSupport, GitKit, GitHubKit, AIKit) deliberately
/// keep the classic semantics, so their nonisolated async functions always run
/// off the main actor. They spawn processes and parse large outputs, and that
/// work must never land on the main thread just because a main-actor model
/// awaited it.
let approachable: [SwiftSetting] = common + [
    .enableUpcomingFeature("NonisolatedNonsendingByDefault"),
]

/// Grammars for syntax color in diffs, as SwiftPM packages:
/// (repository, oldest release, product). Swift's is with the package's
/// other dependencies below. CSS, JavaScript, Lua, Python, and YAML are
/// vendored instead (Vendor/Grammars/README.md).
let grammarPackages: [(url: String, version: Version, product: String)] = [
    ("https://github.com/tree-sitter/tree-sitter-bash", "0.25.1", "TreeSitterBash"),
    ("https://github.com/tree-sitter/tree-sitter-c", "0.24.2", "TreeSitterC"),
    ("https://github.com/tree-sitter/tree-sitter-cpp", "0.23.4", "TreeSitterCPP"),
    ("https://github.com/tree-sitter/tree-sitter-c-sharp", "0.25.1", "TreeSitterCSharp"),
    ("https://github.com/tree-sitter/tree-sitter-go", "0.25.0", "TreeSitterGo"),
    ("https://github.com/tree-sitter/tree-sitter-html", "0.23.2", "TreeSitterHTML"),
    ("https://github.com/tree-sitter/tree-sitter-java", "0.23.5", "TreeSitterJava"),
    ("https://github.com/tree-sitter/tree-sitter-json", "0.24.8", "TreeSitterJSON"),
    ("https://github.com/fwcd/tree-sitter-kotlin", "0.3.8", "TreeSitterKotlin"),
    ("https://github.com/tree-sitter-grammars/tree-sitter-markdown", "0.5.4", "TreeSitterMarkdown"),
    ("https://github.com/tree-sitter-grammars/tree-sitter-objc", "3.0.2", "TreeSitterObjc"),
    ("https://github.com/tree-sitter/tree-sitter-php", "0.26.0", "TreeSitterPHP"),
    ("https://github.com/tree-sitter/tree-sitter-ruby", "0.23.1", "TreeSitterRuby"),
    ("https://github.com/tree-sitter/tree-sitter-rust", "0.24.2", "TreeSitterRust"),
    ("https://github.com/tree-sitter-grammars/tree-sitter-svelte", "1.0.2", "TreeSitterSvelte"),
    ("https://github.com/tree-sitter-grammars/tree-sitter-toml", "0.7.0", "TreeSitterTOML"),
    ("https://github.com/tree-sitter/tree-sitter-typescript", "0.23.2", "TreeSitterTypeScript"),
]

/// The vendored grammars (Vendor/Grammars), whose release manifests leave
/// out their scanners.
let vendoredGrammars = ["TreeSitterCSS", "TreeSitterJavaScript", "TreeSitterLua", "TreeSitterPython", "TreeSitterYAML"]

/// A vendored grammar: the release's parser and scanner, its queries as
/// resources, its Swift binding header. Warnings are off for its C, as
/// SwiftPM turns them off for packages it fetches: the code is upstream's,
/// unmodified.
func vendoredGrammar(_ name: String, exclude: [String] = []) -> Target {
    .target(
        name: name,
        path: "Vendor/Grammars/\(name)",
        exclude: ["LICENSE"] + exclude,
        sources: ["src/parser.c", "src/scanner.c"],
        resources: [.copy("queries")],
        publicHeadersPath: "bindings/swift",
        cSettings: [.headerSearchPath("src"), .unsafeFlags(["-w"])]
    )
}

let package = Package(
    name: "EspalierKit",
    platforms: [.macOS(.v27), .iOS(.v27)],
    products: [
        .library(
            name: "EspalierKit",
            targets: [
                "EspalierSupport",
                "GitKit",
                "GitHubKit",
                "AIKit",
                "EspalierCore",
                "EspalierUI",
            ]
        ),
        // The helper git runs, for the Xcode target that ships it.
        .library(name: "EspalierAskpass", targets: ["EspalierAskpass"]),
        // What the iPhone app's extensions share with it.
        .library(name: "EspalierLink", targets: ["EspalierLink"]),
        // The iPhone app, and what its extensions use: the widgets draw in
        // its look and read what it keeps; the notifications only read.
        .library(name: "EspalierPhone", targets: ["EspalierPhone"]),
        .library(name: "EspalierPhoneWidgets", targets: ["EspalierPhoneWidgets"]),
        .library(name: "EspalierPhoneData", targets: ["EspalierPhoneData"]),
    ],
    dependencies: [
        .package(url: "https://github.com/tree-sitter/swift-tree-sitter", from: "0.10.0"),
        // The C library SwiftTreeSitter wraps; EspalierSyntax imports it
        // directly. SwiftTreeSitter's own range keeps it on 0.25.
        .package(url: "https://github.com/tree-sitter/tree-sitter", from: "0.25.10"),
        // Exact, as no range resolves to a release that builds: only the
        // `-with-generated-files` tags have the generated parser, and SemVer
        // reads them as prereleases, older than the plain tags without it.
        .package(url: "https://github.com/alex-pinkus/tree-sitter-swift", exact: "0.7.4-with-generated-files"),
        // App updates: the appcast at Info.plist's SUFeedURL.
        .package(url: "https://github.com/sparkle-project/Sparkle", from: "2.11.1"),
    ] + grammarPackages.map { .package(url: $0.url, from: $0.version) },
    targets: [
        // Shared, dependency-free utilities: Keychain, logging, file helpers.
        .target(
            name: "EspalierSupport",
            swiftSettings: common
        ),

        // The bundled fonts, for the Mac and the iPhone app: the files are
        // copied as they are, each family with its license
        // (Resources/Fonts/SOURCES.md).
        .target(
            name: "EspalierFonts",
            resources: [.copy("Resources/Fonts")],
            swiftSettings: common
        ),

        // What the Mac and the iPhone app share: what they show and say,
        // pairing, the encryption, and the relay connection. For macOS and
        // iOS, on Foundation and CryptoKit alone.
        .target(
            name: "EspalierLink",
            swiftSettings: common
        ),

        // What the iPhone app shares with its extensions: the pairing in the
        // Keychain, the board's summary, the Live Activity's attributes, and
        // reading a push.
        .target(
            name: "EspalierPhoneData",
            dependencies: ["EspalierLink"],
            swiftSettings: common
        ),

        // The iPhone app's look: the Mac's palettes and background tints as
        // plain values, the fonts, the mark, and the pills, for the app and
        // its widgets.
        .target(
            name: "EspalierPhoneDesign",
            dependencies: ["EspalierFonts", "EspalierLink", "EspalierPhoneData"],
            swiftSettings: approachable + [.defaultIsolation(MainActor.self)]
        ),

        // The iPhone app's widget and Live Activity, for iOS alone.
        .target(
            name: "EspalierPhoneWidgets",
            dependencies: ["EspalierLink", "EspalierPhoneData", "EspalierPhoneDesign"],
            swiftSettings: approachable + [.defaultIsolation(MainActor.self)]
        ),

        // The iPhone app: its models, which build and are tested on the Mac,
        // and its screens, for iOS alone.
        .target(
            name: "EspalierPhone",
            dependencies: ["EspalierLink", "EspalierPhoneData", "EspalierPhoneDesign", "EspalierPhoneWidgets"],
            swiftSettings: approachable + [.defaultIsolation(MainActor.self)]
        ),

        // Git: process runner over the bundled git, one file per git command,
        // parsers, error mapping, progress, hooks environment.
        .target(
            name: "GitKit",
            dependencies: ["EspalierSupport"],
            swiftSettings: common
        ),

        // GitHub REST/GraphQL client, OAuth device flow, accounts.
        .target(
            name: "GitHubKit",
            dependencies: ["EspalierSupport"],
            swiftSettings: common
        ),

        // Bring-your-own-key AI providers, commit message and conflict prompts.
        .target(
            name: "AIKit",
            dependencies: ["EspalierSupport"],
            swiftSettings: common
        ),

        // @Observable app and repository models, watcher, background fetch,
        // persistence, askpass server.
        .target(
            name: "EspalierCore",
            dependencies: ["EspalierSupport", "EspalierAskpass", "EspalierLink", "GitKit", "GitHubKit", "AIKit"],
            swiftSettings: approachable
        ),

        // The helper git runs for askpass, credentials, and hooks, and the
        // wire format it shares with EspalierCore's server. Foundation only.
        .target(
            name: "EspalierAskpass",
            swiftSettings: common
        ),

        // The helper as a program, so tests can run it end to end. The app
        // ships the Xcode target espalier-askpass, which is the same.
        .executableTarget(
            name: "EspalierAskpassHelper",
            dependencies: ["EspalierAskpass"],
            swiftSettings: common
        ),

        // Syntax color: tree-sitter, the grammars, and the language for a
        // file. Classic concurrency, so parsing stays off the main actor.
        .target(
            name: "EspalierSyntax",
            dependencies: [
                .product(name: "SwiftTreeSitter", package: "swift-tree-sitter"),
                .product(name: "TreeSitter", package: "tree-sitter"),
                .product(name: "TreeSitterSwift", package: "tree-sitter-swift"),
            ]
                + grammarPackages.map { .product(name: $0.product, package: String($0.url.split(separator: "/").last!)) }
                + vendoredGrammars.map { .target(name: $0) },
            swiftSettings: common
        ),
        vendoredGrammar("TreeSitterCSS"),
        vendoredGrammar("TreeSitterJavaScript"),
        vendoredGrammar("TreeSitterLua"),
        vendoredGrammar("TreeSitterPython"),
        vendoredGrammar("TreeSitterYAML", exclude: ["src/schema.core.c", "src/schema.json.c", "src/schema.legacy.c"]),

        // SwiftUI and AppKit views.
        .target(
            name: "EspalierUI",
            dependencies: [
                "EspalierSupport", "EspalierFonts", "EspalierLink", "GitKit", "GitHubKit", "AIKit", "EspalierCore",
                "EspalierSyntax",
                .product(name: "Sparkle", package: "Sparkle"),
            ],
            swiftSettings: approachable + [.defaultIsolation(MainActor.self)]
        ),

        // Test-only helpers and desktop's fixture repositories, shared by every
        // test target. Not part of any product.
        .target(
            name: "TestSupport",
            dependencies: ["EspalierSupport", "GitKit", "GitHubKit"],
            path: "Tests/TestSupport",
            resources: [.copy("Resources/fixtures")],
            swiftSettings: common
        ),

        // Test-only helpers for EspalierCore's models:
        // test doubles for the app environment's seams and model fixtures,
        // shared by EspalierCore's and EspalierUI's tests.
        .target(
            name: "EspalierCoreTestSupport",
            dependencies: ["EspalierCore", "EspalierLink", "EspalierSupport", "GitKit", "GitHubKit", "AIKit", "TestSupport"],
            path: "Tests/EspalierCoreTestSupport",
            swiftSettings: approachable
        ),

        .testTarget(
            name: "EspalierSupportTests",
            dependencies: ["EspalierSupport", "TestSupport"],
            swiftSettings: common
        ),
        .testTarget(
            name: "EspalierLinkTests",
            dependencies: ["EspalierLink", "TestSupport"],
            swiftSettings: common
        ),
        .testTarget(
            name: "EspalierPhoneTests",
            dependencies: ["EspalierPhone", "EspalierPhoneData", "EspalierLink", "TestSupport"],
            swiftSettings: approachable
        ),
        .testTarget(
            name: "GitKitTests",
            dependencies: ["GitKit", "TestSupport"],
            swiftSettings: common
        ),
        .testTarget(
            name: "GitHubKitTests",
            dependencies: ["GitHubKit", "TestSupport"],
            swiftSettings: common
        ),
        .testTarget(
            name: "AIKitTests",
            dependencies: ["AIKit", "TestSupport"],
            swiftSettings: common
        ),
        .testTarget(
            name: "EspalierCoreTests",
            dependencies: ["EspalierCore", "EspalierAskpass", "EspalierLink", "GitKit", "GitHubKit", "TestSupport", "EspalierCoreTestSupport", "EspalierAskpassHelper"],
            swiftSettings: approachable
        ),
        .testTarget(
            name: "EspalierSyntaxTests",
            dependencies: ["EspalierSyntax"],
            swiftSettings: common
        ),
        .testTarget(
            name: "EspalierUITests",
            dependencies: ["EspalierUI", "EspalierCore", "EspalierLink", "TestSupport", "EspalierCoreTestSupport"],
            swiftSettings: approachable
        ),
        // Captures: views drawn to PNGs to look at, never compared. They run
        // only when ESPALIER_CAPTURES names a folder (scripts/capture.sh).
        .testTarget(
            name: "EspalierCaptures",
            dependencies: ["EspalierUI", "EspalierCore", "EspalierLink", "GitKit", "GitHubKit", "AIKit", "TestSupport", "EspalierCoreTestSupport"],
            swiftSettings: approachable
        ),
    ]
)
