// The identifiers the iPhone gets for work and files: hashes, so they're
// ASCII whatever a path's bytes are, the same in each launch, and say
// nothing of the path. The Mac finds what one names among what it listed;
// it never turns one back into a path.

import CryptoKit
import EspalierLink
import Foundation

func phoneWorkID(_ key: WorktreeKey) -> WorkID {
    WorkID(rawValue: hash(key.repositoryID.description, key.path))
}

func phoneFileID(_ path: String) -> FileID {
    FileID(rawValue: hash(path))
}

/// The first 16 bytes of the parts' SHA-256, in hexadecimal. No path has
/// the zero byte between the parts.
private func hash(_ parts: String...) -> String {
    var hasher = SHA256()
    for part in parts {
        hasher.update(data: Data(part.utf8))
        hasher.update(data: Data([0]))
    }
    return hasher.finalize().prefix(16).map { byte in
        let digits = String(byte, radix: 16)
        return byte < 16 ? "0" + digits : digits
    }.joined()
}
