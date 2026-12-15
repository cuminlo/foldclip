import Foundation

/// Splits text into matched / unmatched pieces for search highlighting.
public enum SearchHighlight {
    public struct Segment: Equatable, Hashable, Sendable {
        public var text: String
        public var isMatch: Bool

        public init(text: String, isMatch: Bool) {
            self.text = text
            self.isMatch = isMatch
        }
    }

    /// Every whitespace-separated token of `query`, compared case- and diacritic-insensitively.
    public static func segments(of text: String, matching query: String) -> [Segment] {
        let tokens = query.split(whereSeparator: \.isWhitespace).map(String.init)
        guard !tokens.isEmpty else {
            return [Segment(text: text, isMatch: false)]
        }
        var matches: [Range<String.Index>] = []
        for token in tokens {
            var remaining = text.startIndex..<text.endIndex
            while let found = text.range(of: token, options: [.caseInsensitive, .diacriticInsensitive], range: remaining) {
                matches.append(found)
                remaining = found.upperBound..<text.endIndex
            }
        }
        guard !matches.isEmpty else {
            return [Segment(text: text, isMatch: false)]
        }
        matches.sort { $0.lowerBound < $1.lowerBound }

        var segments: [Segment] = []
        var cursor = text.startIndex
        for range in matches where range.lowerBound >= cursor {
            if range.lowerBound > cursor {
                segments.append(Segment(text: String(text[cursor..<range.lowerBound]), isMatch: false))
            }
            segments.append(Segment(text: String(text[range]), isMatch: true))
            cursor = range.upperBound
        }
        if cursor < text.endIndex {
            segments.append(Segment(text: String(text[cursor...]), isMatch: false))
        }
        return segments
    }
}
