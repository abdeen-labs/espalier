// Reading a file that's nothing but a file: not through a symbolic link,
// and not from a pipe or a device, which can wait or go on forever.

import Darwin
import Foundation

/// The first `limit` bytes of the file at `path`, or nil when what's there
/// isn't a regular file.
public func readRegularFile(atPath path: String, upTo limit: Int) throws -> Data? {
    let descriptor = open(path, O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC)
    guard descriptor >= 0 else {
        if errno == ELOOP {
            return nil
        }
        throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
    }
    let handle = FileHandle(fileDescriptor: descriptor, closeOnDealloc: true)
    var info = stat()
    guard fstat(descriptor, &info) == 0, info.st_mode & S_IFMT == S_IFREG else {
        return nil
    }
    return try handle.read(upToCount: limit) ?? Data()
}
