// Which links the workspace opens. A link from a server or a repository
// opens only as a web page or an email address; the workspace itself opens
// files, web pages, email addresses, and System Settings panes, and no
// other scheme. It reads the document types an app declares from the app's
// Info.plist.

@testable import EspalierCore
import EspalierCoreTestSupport
import EspalierSupport
import Foundation
import Testing
import TestSupport

@Suite("Workspace service") @MainActor
struct WorkspaceServiceTests {
    @Test("opens a link from a server or a repository only as a web page or an email address", arguments: [
        NamedCase("https", (url: "https://github.com/octocat/hello", opens: true)),
        NamedCase("http", (url: "http://ghe.example.com/octocat/hello", opens: true)),
        NamedCase("https, in capitals", (url: "HTTPS://github.com/octocat/hello", opens: true)),
        NamedCase("an app, as a file URL", (url: "file:///Applications/Calculator.app", opens: false)),
        NamedCase("a file", (url: "file:///Users/joe/espalier/README.md", opens: false)),
        NamedCase("a System Settings pane", (url: "x-apple.systempreferences:com.apple.Appearance-Settings.extension", opens: false)),
        NamedCase("mail", (url: "mailto:joe@example.com", opens: true)),
        NamedCase("another app's links", (url: "x-github-client://openRepo/https://github.com/octocat/hello", opens: false)),
        NamedCase("javascript", (url: "javascript:alert(1)", opens: false)),
        NamedCase("ssh", (url: "ssh://git@github.com/octocat/hello.git", opens: false)),
    ])
    func webLinks(_ testCase: NamedCase<(url: String, opens: Bool)>) throws {
        let url = try #require(URL(string: testCase.value.url))
        let workspace = RecordingWorkspace()
        #expect(workspace.openWebLink(url) == testCase.value.opens)
        #expect(workspace.openedURLs == (testCase.value.opens ? [url] : []))
    }

    @Test("opens files, web pages, email addresses, and System Settings panes, and no other links", arguments: [
        NamedCase("a file", (url: "file:///Users/joe/espalier/README.md", opens: true)),
        NamedCase("https", (url: "https://github.com/octocat/hello", opens: true)),
        NamedCase("http", (url: "http://ghe.example.com/octocat/hello", opens: true)),
        NamedCase("https, in capitals", (url: "HTTPS://github.com/octocat/hello", opens: true)),
        NamedCase("a System Settings pane", (url: "x-apple.systempreferences:com.apple.Appearance-Settings.extension", opens: true)),
        NamedCase("mail", (url: "mailto:joe@example.com", opens: true)),
        NamedCase("another app's links", (url: "x-github-client://openRepo/https://github.com/octocat/hello", opens: false)),
        NamedCase("an editor's links", (url: "vscode://file/Users/joe/espalier/README.md", opens: false)),
        NamedCase("javascript", (url: "javascript:alert(1)", opens: false)),
        NamedCase("ssh", (url: "ssh://git@github.com/octocat/hello.git", opens: false)),
        NamedCase("a file share", (url: "smb://server.example.com/share", opens: false)),
        NamedCase("ftp", (url: "ftp://example.com/x", opens: false)),
    ])
    func opens(_ testCase: NamedCase<(url: String, opens: Bool)>) throws {
        let url = try #require(URL(string: testCase.value.url))
        #expect(NSWorkspaceService.opens(url) == testCase.value.opens)
    }

    @Test("reads the document types an app declares from its Info.plist, and none from an app without one")
    func documentTypes() throws {
        let directory = try createTempDirectory()
        let runner = try makeFakeApplication(
            in: directory,
            named: "Runner.app",
            bundleIdentifier: "com.example.runner",
            documentTypes: [
                ["CFBundleTypeRole": "Shell", "LSItemContentTypes": ["public.unix-executable"]],
                ["CFBundleTypeRole": "Editor", "CFBundleTypeExtensions": ["command", "sh"]],
                ["CFBundleTypeName": "Folder", "LSItemContentTypes": ["public.folder"]],
            ]
        )
        let workspace = NSWorkspaceService()
        #expect(workspace.documentTypes(ofApplicationAt: URL(exactFilePath: runner, isDirectory: true)) == [
            ApplicationDocumentType(role: "Shell", contentTypes: ["public.unix-executable"]),
            ApplicationDocumentType(role: "Editor", filenameExtensions: ["command", "sh"]),
            ApplicationDocumentType(role: nil, contentTypes: ["public.folder"]),
        ])

        let bare = try makeFakeApplication(in: directory, named: "Bare.app")
        #expect(workspace.documentTypes(ofApplicationAt: URL(exactFilePath: bare, isDirectory: true)).isEmpty)
        #expect(workspace.documentTypes(ofApplicationAt: URL(exactFilePath: POSIXPath.join(directory, "Gone.app"), isDirectory: true)).isEmpty)
    }
}
