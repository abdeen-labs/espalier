// A file's diff for the iPhone, made as the Mac's diff view makes it and
// ready to draw: hunks with syntax color, or an image no larger than a
// phone shows.

import CoreGraphics
import EspalierLink
import EspalierSupport
import Foundation
import GitKit
import ImageIO
import UniformTypeIdentifiers

/// The most lines of a diff the iPhone gets.
let phoneDiffLineLimit = 5000
/// The most pixels an image's longer side has.
let phoneImageLimit = 1600
/// The largest image read from the disk, and the most pixels one decoded
/// has: past them it shows as a binary file.
let phoneImageByteLimit = 50 * 1024 * 1024
private let phoneImagePixelLimit = 100_000_000

/// What a diff compares.
enum PhoneDiffSource: Sendable {
    /// The commit the work is compared with, to the working tree.
    case workingTree(since: String)
    case commit(sha: String)
}

/// Loads `file`'s diff. The diff of a file in the working tree has the
/// content ID the file had just before, so a diff made while the file was
/// being written never passes for the newer content's.
@concurrent
func loadPhoneDiff(
    _ repository: Repository,
    _ file: CommittedFileChange,
    _ source: PhoneDiffSource,
    presentation: any PhonePresentation
) async throws -> FileDiff {
    let contentID: String
    let diff: Diff
    var sources: (old: ContentsSource?, new: ContentsSource?)
    switch source {
    case .workingTree(let commit):
        contentID = try await getContentIDs(repository, [file])[ExactString(file.path)] ?? deletedContentID
        // The iPhone never gets what a symbolic link leads to.
        diff = try await getWorkingTreeDiff(repository, file, since: commit, imageLimit: phoneImageByteLimit)
        sources = workingTreeContentsSources(file, in: repository)
        if case .file(let path)? = sources.new {
            sources.new = .regularFile(path)
        }
    case .commit(let sha):
        contentID = sha
        diff = try await getCommitDiff(repository, file, sha)
        sources = committedContentsSources(file)
    }
    return FileDiff(
        file: phoneFileID(file.path),
        contentID: contentID,
        content: try await content(of: diff, repository, file, sources, presentation)
    )
}

@concurrent
private func content(
    of diff: Diff,
    _ repository: Repository,
    _ file: CommittedFileChange,
    _ sources: (old: ContentsSource?, new: ContentsSource?),
    _ presentation: any PhonePresentation
) async throws -> FileDiff.Content {
    switch diff {
    case .text(let text):
        let contents = await loadFileContents(repository, fileID: file.id, old: sources.old, new: sources.new)
        try Task.checkCancellation()
        return .text(await textContent(text, file, contents, presentation))
    case .largeText(let text):
        // One with too many lines can still show its first ones, without
        // syntax color. One with a very long line can't.
        let hasLongLine = text.hunks.contains { $0.lines.contains { $0.text.utf8.count > MaxCharactersPerLine } }
        return hasLongLine ? .tooLarge : .text(await textContent(text, file, nil, presentation))
    case .image(let image):
        let old = image.previous.flatMap { phoneImage($0.rawContents) }
        let new = image.current.flatMap { phoneImage($0.rawContents) }
        // Without a side it should have, it would look added or deleted.
        let isWhole = (sources.old == nil || old != nil) && (sources.new == nil || new != nil)
        return isWhole ? .image(ImageDiffContent(old: old, new: new)) : .binary
    case .binary:
        return .binary
    case .submodule(let submodule):
        return .submodule(old: submodule.oldSHA, new: submodule.newSHA)
    case .unrenderable:
        return .unrenderable
    }
}

@concurrent
private func textContent(
    _ text: some TextDiffData,
    _ file: CommittedFileChange,
    _ contents: DiffFileContents?,
    _ presentation: any PhonePresentation
) async -> TextDiffContent {
    let (hunks, omitted) = await presentation.hunks(
        of: PhoneDiffText(
            hunks: text.hunks,
            maxLineNumber: text.maxLineNumber,
            path: file.path,
            oldPath: getOldPathOrDefault(file),
            contents: contents
        ),
        lineLimit: phoneDiffLineLimit
    )
    return TextDiffContent(hunks: hunks, omittedLineCount: omitted, hasHiddenBidiCharacters: text.hasHiddenBidiChars)
}

/// `data`'s image, at most `phoneImageLimit` pixels on its longer side, as
/// a PNG if it's transparent, else a JPEG; nil when it isn't an image.
func phoneImage(_ data: Data) -> Data? {
    let options = [kCGImageSourceShouldCache: false] as CFDictionary
    guard let source = CGImageSourceCreateWithData(data as CFData, options),
          let properties = CGImageSourceCopyPropertiesAtIndex(source, 0, options) as? [CFString: Any],
          let width = properties[kCGImagePropertyPixelWidth] as? Int, let height = properties[kCGImagePropertyPixelHeight] as? Int,
          width > 0, height > 0, width <= phoneImagePixelLimit / height,
          let image = CGImageSourceCreateThumbnailAtIndex(source, 0, [
              kCGImageSourceCreateThumbnailFromImageAlways: true,
              kCGImageSourceCreateThumbnailWithTransform: true,
              kCGImageSourceThumbnailMaxPixelSize: phoneImageLimit,
          ] as CFDictionary)
    else {
        return nil
    }
    let isOpaque = switch image.alphaInfo {
    case .none, .noneSkipFirst, .noneSkipLast: true
    default: false
    }
    let output = NSMutableData()
    let type: UTType = isOpaque ? .jpeg : .png
    guard let destination = CGImageDestinationCreateWithData(output, type.identifier as CFString, 1, nil) else {
        return nil
    }
    CGImageDestinationAddImage(destination, image, [kCGImageDestinationLossyCompressionQuality: 0.8] as CFDictionary)
    return CGImageDestinationFinalize(destination) ? output as Data : nil
}
