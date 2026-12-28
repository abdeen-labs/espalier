// Files as the lists show them: by folder, each folder's in a card.

import EspalierLink
import Foundation

nonisolated enum FileGroup {
    enum Row: Identifiable, Equatable {
        case folder(String)
        /// A file, and whether it's at an end of its folder's card.
        case file(WorkFile, isFirst: Bool, isLast: Bool)

        var id: String {
            switch self {
            case .folder(let name): "folder \(name)"
            case .file(let file, _, _): "file \(file.id.rawValue)"
            }
        }
    }

    /// The files with each folder's together, the folders in the order their
    /// first files come: the order they're listed and read in.
    static func ordered(_ files: [WorkFile]) -> [WorkFile] {
        folders(files).flatMap(\.files)
    }

    static func rows(_ files: [WorkFile]) -> [Row] {
        folders(files).flatMap { folder -> [Row] in
            [.folder(folder.name)] + folder.files.enumerated().map { index, file in
                .file(file, isFirst: index == 0, isLast: index == folder.files.count - 1)
            }
        }
    }

    private static func folders(_ files: [WorkFile]) -> [(name: String, files: [WorkFile])] {
        var folders: [(name: String, files: [WorkFile])] = []
        // By their bytes: git tells apart names Swift's strings don't.
        var places: [[UInt8]: Int] = [:]
        for file in files {
            let name = file.folder
            let key = Array(name.utf8)
            if let place = places[key] {
                folders[place].files.append(file)
            } else {
                places[key] = folders.count
                folders.append((name, [file]))
            }
        }
        return folders
    }
}
