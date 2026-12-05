// Which of a diff line's characters read right to left. A line of code
// reads left to right, and Arabic or Hebrew in it reads right to left: a
// run of it, with the spaces, punctuation, and numbers inside, takes the
// columns it would left to right, and is laid out right to left in them
// (`LineLayout`'s right-to-left runs). The levels are the Unicode
// Bidirectional Algorithm's for a left-to-right paragraph: 0 for left to
// right, 1 for right to left, 2 for a number inside right-to-left text.
// Embeddings, overrides, and isolates take no part: the diff shows those
// format characters as nothing and orders text as if they weren't there.

import Foundation

/// The bidirectional levels of a line's characters.
nonisolated enum BidiLevels {
    /// Each scalar's level in a left-to-right paragraph, nil when the text
    /// has nothing that reads right to left.
    static func resolve(_ scalars: [Unicode.Scalar]) -> [UInt8]? {
        guard scalars.contains(where: { $0.value >= 0x0590 && isRightToLeftScript($0.value) }) else {
            return nil
        }
        var types = scalars.map(bidiClass)
        // Boundary neutrals take no part (X9); they take the level before.
        let active = types.indices.filter { types[$0] != .boundaryNeutral }
        guard active.contains(where: { [.right, .arabicLetter, .arabicNumber].contains(types[$0]) }) else {
            return nil
        }
        let original = types

        // W1: a mark takes the type of the character it's on.
        var previous = BidiClass.left
        for index in active {
            if types[index] == .nonspacingMark {
                types[index] = previous
            }
            previous = types[index]
        }
        // W2, W3: a European number after an Arabic letter is an Arabic
        // number, and Arabic letters are right to left.
        var strong = BidiClass.left
        for index in active {
            switch types[index] {
            case .left, .right:
                strong = types[index]
            case .arabicLetter:
                strong = .arabicLetter
                types[index] = .right
            case .europeanNumber where strong == .arabicLetter:
                types[index] = .arabicNumber
            default:
                break
            }
        }
        // W4: one separator between two numbers of a kind is that kind.
        if active.count > 2 {
            for position in 1..<(active.count - 1) {
                let index = active[position]
                let before = types[active[position - 1]]
                let after = types[active[position + 1]]
                if before == after {
                    if types[index] == .europeanSeparator, before == .europeanNumber {
                        types[index] = .europeanNumber
                    } else if types[index] == .commonSeparator, before == .europeanNumber || before == .arabicNumber {
                        types[index] = before
                    }
                }
            }
        }
        // W5: terminators next to a European number are part of it.
        var position = 0
        while position < active.count {
            guard types[active[position]] == .europeanTerminator else {
                position += 1
                continue
            }
            var end = position
            while end < active.count, types[active[end]] == .europeanTerminator {
                end += 1
            }
            let before = position > 0 ? types[active[position - 1]] : .left
            let after = end < active.count ? types[active[end]] : .left
            if before == .europeanNumber || after == .europeanNumber {
                for terminator in position..<end {
                    types[active[terminator]] = .europeanNumber
                }
            }
            position = end
        }
        // W6, W7: the other separators and terminators are neutral, and a
        // European number in left-to-right text is left to right.
        strong = .left
        for index in active {
            switch types[index] {
            case .europeanSeparator, .europeanTerminator, .commonSeparator:
                types[index] = .otherNeutral
            case .left, .right:
                strong = types[index]
            case .europeanNumber where strong == .left:
                types[index] = .left
            default:
                break
            }
        }

        resolveBrackets(scalars, original: original, types: &types, active: active)

        // N1, N2: neutrals between text of one direction take it (numbers
        // count as right to left); the rest are left to right.
        position = 0
        while position < active.count {
            guard types[active[position]].isNeutral else {
                position += 1
                continue
            }
            var end = position
            while end < active.count, types[active[end]].isNeutral {
                end += 1
            }
            let before = position > 0 ? types[active[position - 1]].direction : .left
            let after = end < active.count ? types[active[end]].direction : .left
            for neutral in position..<end {
                types[active[neutral]] = before == after ? before : .left
            }
            position = end
        }

        // I1: right to left is level 1, a number level 2.
        var levels = [UInt8](repeating: 0, count: scalars.count)
        var level: UInt8 = 0
        for index in scalars.indices {
            switch types[index] {
            case .boundaryNeutral: break
            case .right: level = 1
            case .arabicNumber, .europeanNumber: level = 2
            default: level = 0
            }
            levels[index] = level
        }
        // L1: a tab, and the spaces before it, are left to right.
        for index in scalars.indices where original[index] == .segmentSeparator {
            levels[index] = 0
            var space = index - 1
            while space >= 0, original[space] == .whitespace || original[space] == .boundaryNeutral {
                levels[space] = 0
                space -= 1
            }
        }
        return levels.contains(where: { $0 > 0 }) ? levels : nil
    }

    /// N0: a pair of brackets around text takes one direction: left to
    /// right when there's left-to-right text inside, and when the text
    /// inside is right to left, the direction of the text before the pair.
    private static func resolveBrackets(_ scalars: [Unicode.Scalar], original: [BidiClass], types: inout [BidiClass], active: [Int]) {
        var open: [(position: Int, closing: UInt32)] = []
        var pairs: [(opening: Int, closing: Int)] = []
        for (position, index) in active.enumerated() where original[index] == .otherNeutral && types[index] == .otherNeutral {
            let value = scalars[index].value
            if let closing = closingBrackets[value] {
                guard open.count < 63 else {
                    break
                }
                open.append((position, closing))
            } else if let match = open.lastIndex(where: { $0.closing == value }) {
                pairs.append((open[match].position, position))
                open.removeSubrange(match...)
            }
        }
        pairs.sort { $0.opening < $1.opening }
        for pair in pairs {
            var hasLeft = false
            var hasRight = false
            for position in (pair.opening + 1)..<pair.closing {
                switch types[active[position]].direction {
                case .left: hasLeft = true
                case .right: hasRight = true
                default: break
                }
            }
            guard hasLeft || hasRight else {
                continue
            }
            var direction = BidiClass.left
            if !hasLeft {
                // Right-to-left text inside: as the text before the pair.
                var before = pair.opening - 1
                while before >= 0 {
                    let found = types[active[before]].direction
                    if found == .left || found == .right {
                        direction = found
                        break
                    }
                    before -= 1
                }
            }
            types[active[pair.opening]] = direction
            types[active[pair.closing]] = direction
        }
    }

    /// The brackets that pair, by their opening bracket.
    private static let closingBrackets: [UInt32: UInt32] = [
        0x28: 0x29, 0x5B: 0x5D, 0x7B: 0x7D,
        0x2329: 0x232A, 0x27E8: 0x27E9, 0x27EA: 0x27EB,
        0x3008: 0x3009, 0x300A: 0x300B, 0x300C: 0x300D, 0x300E: 0x300F, 0x3010: 0x3011,
        0xFF08: 0xFF09, 0xFF3B: 0xFF3D, 0xFF5B: 0xFF5D,
    ]

    /// Whether a code point is in a block of a right-to-left script:
    /// Hebrew through Arabic Extended-A, the presentation forms, and the
    /// right-to-left scripts of the supplementary planes.
    static func isRightToLeftScript(_ value: UInt32) -> Bool {
        switch value {
        case 0x0590...0x08FF, 0x200F, 0xFB1D...0xFDFF, 0xFE70...0xFEFE, 0x10800...0x10FFF, 0x1E800...0x1EFFF:
            return true
        default:
            return false
        }
    }

    /// A scalar's bidirectional class, from its block and general category.
    private static func bidiClass(_ scalar: Unicode.Scalar) -> BidiClass {
        let value = scalar.value
        if value < 0x80 {
            switch value {
            case 0x09: return .segmentSeparator
            case 0x20: return .whitespace
            case 0x30...0x39: return .europeanNumber
            case 0x41...0x5A, 0x61...0x7A: return .left
            case 0x2B, 0x2D: return .europeanSeparator
            case 0x23...0x25: return .europeanTerminator
            case 0x2C, 0x2E, 0x2F, 0x3A: return .commonSeparator
            case 0x00...0x1F, 0x7F: return .boundaryNeutral
            default: return .otherNeutral
            }
        }
        let category = scalar.properties.generalCategory
        switch category {
        case .nonspacingMark, .enclosingMark:
            return .nonspacingMark
        case .control:
            return .boundaryNeutral
        case .format:
            switch value {
            case 0x200E: return .left
            case 0x200F: return .right
            case 0x061C: return .arabicLetter
            case 0x0600...0x0605, 0x06DD, 0x0890, 0x0891, 0x08E2: return .arabicNumber
            default: return .boundaryNeutral
            }
        case .spaceSeparator:
            return value == 0x00A0 || value == 0x202F ? .commonSeparator : .whitespace
        case .lineSeparator, .paragraphSeparator:
            return .whitespace
        default:
            break
        }
        if isRightToLeftScript(value) {
            switch value {
            case 0x0660...0x0669, 0x066B, 0x066C: return .arabicNumber
            case 0x06F0...0x06F9: return .europeanNumber
            case 0x0609, 0x060A, 0x066A: return .europeanTerminator
            case 0x060C: return .commonSeparator
            case 0x0606, 0x0607, 0x060E, 0x060F, 0x06DE, 0x06E9, 0xFD3E...0xFD4F, 0xFDCF, 0xFDFD...0xFDFF: return .otherNeutral
            case 0x0600...0x07BF, 0x0860...0x08FF, 0xFB50...0xFDFF, 0xFE70...0xFEFE: return .arabicLetter
            default: return .right
            }
        }
        switch value {
        case 0x00B2, 0x00B3, 0x00B9, 0x2070, 0x2074...0x2079, 0x2080...0x2089, 0xFF10...0xFF19:
            return .europeanNumber
        case 0x207A, 0x207B, 0x208A, 0x208B, 0x2212, 0xFE62, 0xFE63, 0xFF0B, 0xFF0D:
            return .europeanSeparator
        case 0x00A2...0x00A5, 0x00B0, 0x00B1, 0x2030...0x2034, 0x20A0...0x20CF, 0x2213, 0xFF03...0xFF05, 0xFFE0, 0xFFE1, 0xFFE5, 0xFFE6:
            return .europeanTerminator
        case 0x2044, 0xFE50, 0xFE52, 0xFE55, 0xFF0C, 0xFF0E, 0xFF0F, 0xFF1A:
            return .commonSeparator
        default:
            break
        }
        switch category {
        case .uppercaseLetter, .lowercaseLetter, .titlecaseLetter, .modifierLetter, .otherLetter,
             .spacingMark, .decimalNumber, .letterNumber, .privateUse, .surrogate, .unassigned:
            return .left
        default:
            return .otherNeutral
        }
    }
}

/// The bidirectional classes the levels are resolved from.
nonisolated private enum BidiClass: Equatable {
    case left, right, arabicLetter
    case europeanNumber, europeanSeparator, europeanTerminator, arabicNumber, commonSeparator
    case nonspacingMark, boundaryNeutral
    case segmentSeparator, whitespace, otherNeutral

    /// Whether neutrals resolve it: a separator, a space, or a symbol.
    var isNeutral: Bool {
        switch self {
        case .segmentSeparator, .whitespace, .otherNeutral: true
        default: false
        }
    }

    /// The direction it gives the neutrals beside it: a number counts as
    /// right to left.
    var direction: BidiClass {
        switch self {
        case .right, .arabicLetter, .europeanNumber, .arabicNumber: .right
        case .left: .left
        default: self
        }
    }
}
