// A commit: its message, who made it and when, and the files it changes.

#if os(iOS)
import EspalierLink
import EspalierPhoneData
import EspalierPhoneDesign
import SwiftUI
import UIKit

struct CommitScreen: View {
    let model: PhoneModel
    let link: LinkModel
    let work: WorkID
    let sha: String
    @State private var detail: CommitDetail?
    @State private var failure: LinkRequestFailure?
    @State private var hasCopied = false
    @Environment(\.theme) private var theme

    var body: some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 0) {
                if let commit = detail?.commit ?? summary {
                    header(commit)
                        .padding(.horizontal, 22)
                }
                if let detail {
                    ForEach(FileGroup.rows(detail.files)) { row in
                        switch row {
                        case .folder(let name):
                            FolderHeader(name: name)
                        case .file(let file, let isFirst, let isLast):
                            FileRow(file: file, hasMark: false) {
                                model.path.append(.reader(work, commit: sha, file: file.id))
                            } toggle: {}
                            .padding(.top, isFirst ? 4 : 0)
                            .padding(.bottom, isLast ? 4 : 0)
                            .background(CardSlice(isFirst: isFirst, isLast: isLast))
                            .padding(.horizontal, 14)
                        }
                    }
                } else if let failure {
                    failed(failure)
                        .padding(.top, 40)
                } else {
                    ArcSpinner()
                        .frame(maxWidth: .infinity)
                        .padding(.top, 60)
                }
            }
            .padding(.top, 12)
            .padding(.bottom, 32)
        }
        .safeAreaInset(edge: .top, spacing: 0) {
            TopBar {
                _ = model.path.popLast()
            } middle: {
                WorkTitle(title: link.card(work)?.title ?? "Commit", head: link.card(work)?.head)
            } trailing: {
                EmptyView()
            }
        }
        .background(theme.backdrop, ignoresSafeAreaEdges: .all)
        .task(id: link.liveCount) { await load() }
    }

    /// What the work's list says of it, until its files come.
    private var summary: CommitSummary? {
        link.details[work]?.commits.first { $0.sha == sha }
    }

    private func load() async {
        guard detail == nil else {
            return
        }
        failure = nil
        do {
            detail = try await link.commit(work, sha: sha)
        } catch {
            if !Task.isCancelled {
                failure = error
            }
        }
    }

    @ViewBuilder
    private func failed(_ failure: LinkRequestFailure) -> some View {
        switch failure {
        case .notConnected:
            CenteredMessage(title: "Not Synced Yet", message: "Commit files will load once your Mac reconnects.", systemImage: "moon.zzz.fill", tint: theme.violet, tiles: .drop)
        case .notFound:
            CenteredMessage(title: "Commit Not Found", message: "This commit is no longer on your Mac.", systemImage: "questionmark.folder", tint: theme.orange, tiles: .fan)
        case .failed, .timedOut:
            CenteredMessage(title: "Couldn't Load Commit", message: "Your Mac couldn't send this commit's details.", systemImage: "exclamationmark.triangle", tint: theme.modified, tiles: .tumble) {
                Button("Try Again") { Task { await load() } }
                    .buttonStyle(.quietCapsule)
            }
        }
    }

    private func header(_ commit: CommitSummary) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(commit.summary)
                .font(PhoneFonts.text(24, .heavy, relativeTo: .title))
                .tracking(-0.3)
                .foregroundStyle(theme.text)
                .accessibilityAddTraits(.isHeader)
            if !commit.body.isEmpty {
                Text(commit.body)
                    .font(PhoneFonts.text(15.5))
                    .foregroundStyle(theme.text2)
                    .padding(.top, 6)
            }
            Text("\(commit.authorName), \(RelativeWording.ago(commit.date, now: model.now()))")
                .font(PhoneFonts.text(15, relativeTo: .subheadline))
                .foregroundStyle(theme.text2)
                .padding(.top, 8)
            HStack(spacing: 7) {
                copyPill(commit)
                if commit.isLocal {
                    LocalPill()
                }
            }
            .padding(.top, 11)
        }
        .textSelection(.enabled)
        .padding(.bottom, 4)
    }

    /// The commit's ID; a tap copies it whole.
    private func copyPill(_ commit: CommitSummary) -> some View {
        Button {
            UIPasteboard.general.string = commit.sha
            hasCopied = true
            Task {
                try? await Task.sleep(for: .seconds(1.5))
                hasCopied = false
            }
        } label: {
            HStack(spacing: 6) {
                Text(String(commit.sha.prefix(7)))
                    .codeFont(13, weight: 500, relativeTo: .footnote)
                Image(systemName: hasCopied ? "checkmark" : "square.on.square")
                    .font(.system(size: 10.5, weight: .bold))
                    .contentTransition(.symbolEffect(.replace))
            }
            .foregroundStyle(theme.text2)
            .padding(.horizontal, 10)
            .padding(.vertical, 3)
            .background(theme.field, in: .capsule)
            .overlay { Capsule().strokeBorder(theme.line2, lineWidth: 1) }
        }
        .buttonStyle(CardButtonStyle())
        .sensoryFeedback(.success, trigger: hasCopied) { !$0 && $1 }
        .accessibilityLabel("Copy commit ID \(commit.sha.prefix(7))")
    }
}
#endif
