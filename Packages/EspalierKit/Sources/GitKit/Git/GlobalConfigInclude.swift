// Ported from desktop #23250: getGlobalConfigPathForIncludes
// (lib/git/config.ts) and updateGlobalInclude (lib/external-authorship.ts),
// with the quoting they write configuration with.
//
// An include Espalier adds to, and removes from, the user's global git
// configuration, written the way git writes the file: under `<file>.lock`,
// created exclusively, and renamed onto the file in one step, keeping its
// permissions. A symbolic link stays one and the file it points at is
// written, as git's lock files follow links. Only the include's lines
// change: git reads the result back, and unless every other entry is still
// there, in the same order, nothing is written.

import Darwin
import EspalierSupport
import Foundation

/// The global configuration file `git config --global` writes to:
/// `GIT_CONFIG_GLOBAL` when it's set; otherwise `~/.gitconfig`, or the XDG
/// file (`$XDG_CONFIG_HOME/git/config`, else `~/.config/git/config`) when
/// it's the only one git can read. The path as git names it, so a symbolic
/// link isn't resolved; the file needn't exist.
///
/// - Throws: When git doesn't name one absolute path (no `HOME`, a line
///   break in it).
public func getGlobalConfigFile() async throws -> String {
    // `git var` prints the XDG file, when there is one, then the user's
    // (only `GIT_CONFIG_GLOBAL`'s when it's set), as git_global_config()
    // chooses between them.
    let result = try await git(["var", "GIT_CONFIG_GLOBAL"], installLocation(), "getGlobalConfigFile")
    var lines = JSCompat.split(result.stdout, "\n")
    if lines.last?.isEmpty == true {
        lines.removeLast()
    }
    guard (1...2).contains(lines.count), let user = lines.last, lines.allSatisfy(POSIXPath.isAbsolute) else {
        throw GitLibError("Git didn't name a global configuration file.")
    }
    if lines.count == 2, access(user, R_OK) != 0, access(lines[0], R_OK) == 0 {
        return lines[0]
    }
    return user
}

/// What `updateGlobalConfigInclude` does with the include.
public enum GlobalConfigIncludeChange: Sendable {
    /// Makes it the last entry of the file, keeping one copy.
    case add
    /// Removes every copy.
    case remove
}

/// Adds an include of `includePath` to the configuration file at
/// `configPath`, as a plain `[include]` section after everything else, or
/// removes every include of it (`change`).
///
/// Adding appends the section, so the rest of the file keeps every byte; an
/// include that's already the last entry stays as it is, and one elsewhere
/// moves to the end. Removing takes out only the include's lines (and its
/// section's header once it's empty), with git, as `git config
/// --unset-all` does. The file is written as git writes it: under
/// `<file>.lock`, which is created exclusively, then renamed onto it,
/// keeping its permissions. A symbolic link stays one, and the file it
/// points at is written; a missing file is created when adding.
///
/// - Returns: Whether the file changed.
/// - Throws: When the lock file exists, git can't read the file, the
///   include's path has a line break, the change would alter any other
///   entry git reads (a value continued past the end of the file, say), or
///   the file changed meanwhile.
@discardableResult
public func updateGlobalConfigInclude(
    _ includePath: String,
    in configPath: String,
    _ change: GlobalConfigIncludeChange
) async throws -> Bool {
    let quotedPath = try quotedConfigValue(includePath)
    let target = resolveConfigSymlinks(configPath)
    // First without the lock, so a file that needn't change isn't locked.
    guard try await changedConfig(try readConfigFile(target)?.data ?? Data(), includePath, quotedPath, change) != nil else {
        return false
    }

    let lock = try ConfigLockFile(path: target + ".lock")
    defer { lock.release() }
    let original = try readConfigFile(target)
    guard let next = try await changedConfig(original?.data ?? Data(), includePath, quotedPath, change) else {
        return false
    }
    // A writer that doesn't take git's lock may have changed it meanwhile.
    guard JSCompat.strictEquals(resolveConfigSymlinks(configPath), target), try readConfigFile(target)?.data == original?.data else {
        throw GitLibError("Your global Git config at \(target) changed while Espalier was changing it. Try again.")
    }
    try lock.commit(next, mode: original?.mode, to: target)
    return true
}

/// `contents` with the include of `includePath` added at the end, or
/// removed (`change`); nil when it needn't change.
///
/// - Throws: When git can't read `contents`, or when what git reads from
///   the result is anything but the entries it read before, without the
///   include's, and the include last when adding.
private func changedConfig(
    _ contents: Data,
    _ includePath: String,
    _ quotedPath: String,
    _ change: GlobalConfigIncludeChange
) async throws -> Data? {
    let entries = try await configEntries(contents)
    let include = Data("include.path\n\(includePath)".utf8)
    let count = entries.filter { $0 == include }.count
    switch change {
    case .add where count == 1 && entries.last == include:
        return nil
    case .remove where count == 0:
        return nil
    default:
        break
    }

    var next = count > 0 ? try await configWithoutValues("include.path", includePath, contents) : contents
    var expected = entries.filter { $0 != include }
    if change == .add {
        // In the file's own line endings, on a line of its own.
        let newline = contents.range(of: Data("\r\n".utf8)) != nil ? "\r\n" : "\n"
        if let last = next.last, last != UInt8(ascii: "\n") {
            next.append(Data(newline.utf8))
        }
        next.append(Data("[include]\(newline)\tpath = \(quotedPath)\(newline)".utf8))
        expected.append(include)
    }
    guard try await configEntries(next) == expected else {
        throw GitLibError("Couldn't change the include in your global Git config without changing other settings in it.")
    }
    return next
}

// MARK: - Configuration syntax

/// `value` as a configuration value in double quotes, its backslashes,
/// quotes, and tabs escaped, as git reads it back.
///
/// - Throws: When it holds a line break or NUL, which Espalier doesn't
///   write into configuration.
public func quotedConfigValue(_ value: String) throws -> String {
    try quotedConfigSubsection(value).replacingOccurrences(of: "\t", with: "\\t")
}

/// `name` as a subsection name, `[section "name"]`: in double quotes, with
/// its backslashes and quotes escaped, the only escapes git reads there.
///
/// - Throws: When it holds a line break or NUL, which a subsection can't.
public func quotedConfigSubsection(_ name: String) throws -> String {
    guard !name.unicodeScalars.contains(where: { $0 == "\n" || $0 == "\r" || $0 == "\0" }) else {
        throw GitLibError("Git configuration can't hold a line break here: \(name.debugDescription)")
    }
    var quoted = "\""
    for scalar in name.unicodeScalars {
        if scalar == "\\" || scalar == "\"" {
            quoted.unicodeScalars.append("\\")
        }
        quoted.unicodeScalars.append(scalar)
    }
    quoted.unicodeScalars.append("\"")
    return quoted
}

/// `path` as a wildmatch pattern that matches only itself, for an
/// `includeIf "gitdir:…"` condition: its backslashes and glob characters
/// (`*`, `?`, `[`, `]`) escaped.
public func literalWildmatchPattern(_ path: String) -> String {
    var pattern = ""
    for scalar in path.unicodeScalars {
        if "\\*?[]".unicodeScalars.contains(scalar) {
            pattern.unicodeScalars.append("\\")
        }
        pattern.unicodeScalars.append(scalar)
    }
    return pattern
}

// MARK: - Reading and writing

/// The entries git reads from configuration `contents`, as `git config
/// --list --null` prints each: the key, a line break, and the value (the key
/// alone for one without a value). Includes aren't followed.
private func configEntries(_ contents: Data) async throws -> [Data] {
    let result = try await git(
        ["config", "--file", "-", "--no-includes", "--null", "--list"],
        installLocation(),
        "configEntries",
        options: GitExecutionOptions(stdin: contents)
    )
    let output = result.stdoutData
    var entries = output.split(separator: 0, omittingEmptySubsequences: false).map { Data($0) }
    if entries.last?.isEmpty == true {
        entries.removeLast()
    }
    return entries
}

/// `contents` with every `key` whose value is exactly `value` removed, by
/// git on a copy in a temporary directory: the entries' lines go, and their
/// section's header with them once nothing's left in it.
private func configWithoutValues(_ key: String, _ value: String, _ contents: Data) async throws -> Data {
    let directory = FileManager.default.temporaryDirectory
        .appending(path: "espalier-config-\(UUID().uuidString)", directoryHint: .isDirectory)
        .path(percentEncoded: false)
    guard mkdir(directory, 0o700) == 0 else {
        throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
    }
    defer { try? FileManager.default.removeItem(atPath: directory) }
    let file = POSIXPath.join(directory, "config")
    let descriptor = open(file, O_WRONLY | O_CREAT | O_EXCL | O_CLOEXEC, 0o600)
    guard descriptor >= 0 else {
        throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
    }
    defer { close(descriptor) }
    try writeAll(descriptor, contents)
    try await git(
        ["config", "--file", file, "--no-includes", "--fixed-value", "--unset-all", "--", key, value],
        directory,
        "configWithoutValues"
    )
    return try readConfigFile(file)?.data ?? Data()
}

/// The file git writes for `path`: symbolic links followed as git's lock
/// files follow them (lockfile.c's resolve_symlink), up to five, a relative
/// target against its link's directory. A link to a file that doesn't exist
/// yet resolves to that file.
func resolveConfigSymlinks(_ path: String) -> String {
    var path = path
    for _ in 0..<5 {
        var buffer = [CChar](repeating: 0, count: Int(PATH_MAX) + 1)
        let count = readlink(path, &buffer, buffer.count - 1)
        guard count >= 0 else {
            break
        }
        let link = String(decoding: buffer[0..<count].map { UInt8(bitPattern: $0) }, as: UTF8.self)
        path = link.hasPrefix("/") ? link : trimmingLastPathComponent(path) + link
    }
    return path
}

/// `path` without its last component, keeping the slash before it
/// (`/a/b` is `/a/`), as lockfile.c's trim_last_path_component.
private func trimmingLastPathComponent(_ path: String) -> String {
    var scalars = Array(path.unicodeScalars)
    while scalars.last == "/" {
        scalars.removeLast()
    }
    while let last = scalars.last, last != "/" {
        scalars.removeLast()
    }
    var result = ""
    result.unicodeScalars.append(contentsOf: scalars)
    return result
}

/// A configuration file's bytes and permissions.
private struct ConfigFileContents {
    var data: Data
    var mode: mode_t
}

/// The file at `path`, nil when there's none.
///
/// - Throws: When it's something other than a regular file, or can't be
///   read.
private func readConfigFile(_ path: String) throws -> ConfigFileContents? {
    let descriptor = open(path, O_RDONLY | O_CLOEXEC)
    guard descriptor >= 0 else {
        if errno == ENOENT {
            return nil
        }
        throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
    }
    defer { close(descriptor) }
    var info = stat()
    guard fstat(descriptor, &info) == 0 else {
        throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
    }
    guard info.st_mode & S_IFMT == S_IFREG else {
        throw GitLibError("\(path) isn't a file.")
    }
    var data = Data()
    var buffer = [UInt8](repeating: 0, count: 64 * 1024)
    while true {
        let count = buffer.withUnsafeMutableBytes { read(descriptor, $0.baseAddress, $0.count) }
        if count > 0 {
            data.append(contentsOf: buffer[0..<count])
        } else if count == 0 {
            break
        } else if errno != EINTR {
            throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
        }
    }
    return ConfigFileContents(data: data, mode: info.st_mode & 0o7777)
}

/// Writes all of `data` to `descriptor`.
private func writeAll(_ descriptor: Int32, _ data: Data) throws {
    try data.withUnsafeBytes { bytes in
        var offset = 0
        while offset < bytes.count {
            let written = write(descriptor, bytes.baseAddress! + offset, bytes.count - offset)
            if written > 0 {
                offset += written
            } else if written < 0, errno == EINTR {
                continue
            } else {
                throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
            }
        }
    }
}

/// `<file>.lock`, created exclusively as git creates it: while it exists git
/// won't write the file. Committing renames it onto the file; releasing an
/// uncommitted lock removes it.
private final class ConfigLockFile {
    let path: String
    private var descriptor: Int32?
    private var isCommitted = false

    /// - Throws: When the lock exists (another git process is writing the
    ///   file, or one quit without removing it), or can't be created.
    init(path: String) throws {
        // Permissions as git gives a new file; `commit` gives an existing
        // file's its own.
        let descriptor = open(path, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW | O_CLOEXEC, 0o666)
        guard descriptor >= 0 else {
            if errno == EEXIST {
                throw GitLibError(
                    "Couldn't change your global Git config because \(path) exists. Another app may be changing it, or a Git process quit without removing it."
                )
            }
            throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
        }
        self.path = path
        self.descriptor = descriptor
    }

    /// Writes `data` into the lock, with `mode` when given, and renames it
    /// onto `target`.
    func commit(_ data: Data, mode: mode_t?, to target: String) throws {
        guard let descriptor else {
            throw GitLibError("\(path) is no longer held.")
        }
        try writeAll(descriptor, data)
        if let mode, fchmod(descriptor, mode) != 0 {
            throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
        }
        guard fsync(descriptor) == 0 else {
            throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
        }
        self.descriptor = nil
        guard close(descriptor) == 0 else {
            throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
        }
        guard rename(path, target) == 0 else {
            throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
        }
        isCommitted = true
    }

    /// Closes the lock and, unless it was committed, removes it.
    func release() {
        if let descriptor {
            self.descriptor = nil
            close(descriptor)
        }
        if !isCommitted {
            unlink(path)
        }
    }
}
