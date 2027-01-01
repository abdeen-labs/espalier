// Ported from desktop/app/src/lib/compare.ts (the string comparisons).

extension JSCompat {
    /// `string.toLowerCase()`: Unicode's default lowercase mapping, scalar by
    /// scalar, including the multi-scalar mappings (`"\u{130}"` becomes
    /// `"i\u{307}"`) and the one context-dependent rule JavaScript applies, a
    /// final capital sigma becoming `"\u{3C2}"`.
    ///
    /// Swift's `lowercased()` uses the same mappings but has no final-sigma
    /// rule, so `"\u{3A3}\u{391}\u{3A3}"` would end in `"\u{3C3}"`.
    public static func toLowerCase(_ string: String) -> String {
        var hasNonASCII = false
        var hasASCIIUpper = false
        for byte in string.utf8 {
            if byte >= 0x80 {
                hasNonASCII = true
                break
            }
            if byte >= 0x41 && byte <= 0x5A {
                hasASCIIUpper = true
            }
        }
        if !hasNonASCII {
            guard hasASCIIUpper else {
                return string
            }
            var lowered = [UInt8]()
            lowered.reserveCapacity(string.utf8.count)
            for byte in string.utf8 {
                lowered.append((byte >= 0x41 && byte <= 0x5A) ? (byte &+ 32) : byte)
            }
            return String(decoding: lowered, as: UTF8.self)
        }

        let scalars = Array(string.unicodeScalars)
        var result = String.UnicodeScalarView()
        for (index, scalar) in scalars.enumerated() {
            if scalar == capitalSigma, isFinalSigma(at: index, in: scalars) {
                result.append(finalSigma)
            } else {
                result.append(contentsOf: scalar.properties.lowercaseMapping.unicodeScalars)
            }
        }
        return String(result)
    }

    /// `compare(x, y)` for strings: `-1` when `x < y`, `1` when `x > y`, and
    /// `0` when they're equal, comparing UTF-16 code units as JavaScript's
    /// `<` does.
    ///
    /// Swift's `<` compares canonically equivalent strings as equal
    /// (`"\u{E9}"` and `"e\u{301}"`) and orders by scalar value, which puts
    /// characters above U+FFFF after U+E000–U+FFFF. The order is visible
    /// (sorted file lists), so this compares code units.
    public static func compare(_ x: String, _ y: String) -> Int {
        let xBytes = x.utf8
        let yBytes = y.utf8
        var xi = xBytes.startIndex
        var yi = yBytes.startIndex
        let xEnd = xBytes.endIndex
        let yEnd = yBytes.endIndex
        while xi < xEnd && yi < yEnd {
            let xb = xBytes[xi]
            let yb = yBytes[yi]
            if xb != yb {
                // Both ASCII: UTF-8 byte order equals UTF-16 code-unit order.
                if xb < 0x80 && yb < 0x80 {
                    return xb < yb ? -1 : 1
                }
                // Non-ASCII difference: compare exact UTF-16 code units.
                return x.utf16.lexicographicallyPrecedes(y.utf16) ? -1 : 1
            }
            xBytes.formIndex(after: &xi)
            yBytes.formIndex(after: &yi)
        }
        if xi == xEnd && yi == yEnd {
            return 0
        }
        return xi == xEnd ? -1 : 1
    }

    /// Compares the two strings in a case-insensitive manner and returns a
    /// value indicating whether these are equal
    public static func caseInsensitiveEquals(_ x: String, _ y: String) -> Bool {
        strictEquals(toLowerCase(x), toLowerCase(y))
    }

    /// Compares the two strings in a case-insensitive manner and returns a
    /// value indicating whether one is greater than the other. When the
    /// return value is used in a sort operation the comparands will be sorted
    /// in ascending order.
    ///
    /// Sort with it as `sorted { JSCompat.caseInsensitiveCompare($0, $1) < 0 }`.
    /// For long lists, lowercasing each string once with `toLowerCase` and
    /// sorting by `compare` gives the same order with less work.
    public static func caseInsensitiveCompare(_ x: String, _ y: String) -> Int {
        compare(toLowerCase(x), toLowerCase(y))
    }

    /// `elements` in `caseInsensitiveCompare`'s order of their paths, the
    /// order every list of changed files has. Elements whose paths differ
    /// only in case keep their order. Each path is lowercased once.
    public static func sortedByPath<Element>(_ elements: [Element], _ path: (Element) -> String) -> [Element] {
        var keyed: [(element: Element, key: String, offset: Int)] = []
        keyed.reserveCapacity(elements.count)
        for (offset, element) in elements.enumerated() {
            keyed.append((element, toLowerCase(path(element)), offset))
        }
        keyed.sort { x, y in
            let order = compare(x.key, y.key)
            return order != 0 ? order < 0 : x.offset < y.offset
        }
        return keyed.map(\.element)
    }

    private static let capitalSigma: Unicode.Scalar = "\u{3A3}"
    private static let finalSigma: Unicode.Scalar = "\u{3C2}"

    /// Unicode's `Final_Sigma` condition: a cased letter comes before the
    /// sigma and none comes after it, skipping case-ignorable scalars (such
    /// as combining marks and `.`) in both directions. A scalar that is both
    /// cased and case-ignorable is skipped, as ICU does.
    private static func isFinalSigma(at index: Int, in scalars: [Unicode.Scalar]) -> Bool {
        func isCasedLetter(_ scalars: some Sequence<Unicode.Scalar>) -> Bool {
            for scalar in scalars where !scalar.properties.isCaseIgnorable {
                return scalar.properties.isCased
            }
            return false
        }
        return isCasedLetter(scalars[..<index].reversed())
            && !isCasedLetter(scalars[(index + 1)...])
    }
}
