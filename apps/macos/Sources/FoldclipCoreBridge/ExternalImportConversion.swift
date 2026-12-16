import AppKit
import CoreGraphics
import Foundation
import ImageIO
import UniformTypeIdentifiers

/// Pasteboard type catalogs for external importers. The payload conversion algorithm is shared;
/// only the supported type identifiers differ between importers.
struct ExternalImportPayloadTypes: Sendable {
    let plainText: [String]
    let rtf: [String]
    let rtfd: [String]
    let html: [String]
    let imagePriority: [String]

    static let maccy = ExternalImportPayloadTypes(
        plainText: ["public.utf8-plain-text", "NSStringPboardType"],
        rtf: ["public.rtf", "NSRTFPboardType"],
        rtfd: [],
        html: ["public.html", "NSHTMLPboardType"],
        imagePriority: [
            "public.png",
            "public.jpeg",
            "public.tiff",
            "public.heic",
            "public.image",
        ]
    )

    static let clipy = ExternalImportPayloadTypes(
        plainText: ["public.utf8-plain-text", "NSStringPboardType"],
        rtf: ["public.rtf", "NSRTFPboardType"],
        rtfd: ["com.apple.flat-rtfd", "NSRTFDPboardType"],
        html: ["public.html", "NSHTMLPboardType"],
        imagePriority: [
            "public.png",
            "public.jpeg",
            "public.tiff",
            "NSTIFFPboardType",
            "public.heic",
            "public.heif",
            "public.image",
        ]
    )
}

/// Lightweight metadata row describing one pasteboard format candidate before loading its BLOB.
struct ExternalImportContentCandidate<ID: Sendable>: Sendable {
    let id: ID
    let type: String
}

/// Accumulates converted `ExternalImportClip` values up to item-count or byte budgets and flushes
/// each chunk immediately so Swift buffers can be released right after FFI submission.
struct ExternalImportChunkBuffer {
    static let defaultMaxClipsPerChunk = 20
    static let defaultMaxChunkPayloadBytes = 8 * 1024 * 1024

    let maxClipsPerChunk: Int
    let maxChunkPayloadBytes: Int

    private var pendingClips: [ExternalImportClip] = []
    private var pendingBytes = 0

    init(
        maxClipsPerChunk: Int = Self.defaultMaxClipsPerChunk,
        maxChunkPayloadBytes: Int = Self.defaultMaxChunkPayloadBytes
    ) {
        self.maxClipsPerChunk = max(1, maxClipsPerChunk)
        self.maxChunkPayloadBytes = max(1, maxChunkPayloadBytes)
    }

    mutating func append(
        _ clip: ExternalImportClip,
        flush: ([ExternalImportClip]) throws -> Void
    ) throws {
        let clipBytes = clip.payload.approximateByteCount
        if !pendingClips.isEmpty
            && (pendingClips.count >= maxClipsPerChunk
                || pendingBytes + clipBytes > maxChunkPayloadBytes)
        {
            try flushPending(flush)
        }
        pendingClips.append(clip)
        pendingBytes += clipBytes
        if pendingClips.count >= maxClipsPerChunk || pendingBytes >= maxChunkPayloadBytes {
            try flushPending(flush)
        }
    }

    mutating func flushRemaining(_ flush: ([ExternalImportClip]) throws -> Void) throws {
        guard !pendingClips.isEmpty else { return }
        try flushPending(flush)
    }

    private mutating func flushPending(_ flush: ([ExternalImportClip]) throws -> Void) throws {
        let chunk = pendingClips
        pendingClips = []
        pendingBytes = 0
        try flush(chunk)
    }
}

extension ExternalImportClipPayload {
    var approximateByteCount: Int {
        switch self {
        case .text(let text):
            return text.utf8.count
        case .image(let bytes):
            return bytes.count
        }
    }
}

enum ExternalImportConversion {
    /// Selects the highest-priority supported format from `candidates` and loads ONLY the BLOB(s)
    /// needed to decode a valid payload. Non-HTML extraction runs in `autoreleasepool` on the
    /// caller's queue; only the `.html` `NSAttributedString` fallback hops to `@MainActor`.
    static func payload<ID: Sendable>(
        from candidates: [ExternalImportContentCandidate<ID>],
        types: ExternalImportPayloadTypes,
        loadData: (ID) throws -> Data?
    ) async throws -> ExternalImportClipPayload? {
        for preferredType in types.imagePriority {
            for candidate in candidates where matches(type: candidate.type, expected: preferredType) {
                if let png = try autoreleasepool(invoking: { () throws -> Data? in
                    guard let data = try loadData(candidate.id) else { return nil }
                    return imagePayload(forType: preferredType, data: data)
                }) {
                    return .image(png)
                }
            }
        }

        let backgroundTextAttempts: [([String], (Data) -> String?)] = [
            (types.plainText, { String(data: $0, encoding: .utf8) }),
            (types.rtf, { attributedText(from: $0, documentType: .rtf) }),
            (types.rtfd, { attributedText(from: $0, documentType: .rtfd) }),
        ]
        for (catalog, extract) in backgroundTextAttempts {
            if let text = try firstBackgroundText(
                from: candidates,
                types: catalog,
                loadData: loadData,
                extract: extract
            ) {
                return .text(text)
            }
        }

        for preferredType in types.html {
            for candidate in candidates where matches(type: candidate.type, expected: preferredType) {
                guard let data = try loadData(candidate.id), !data.isEmpty else {
                    continue
                }
                let text = await MainActor.run {
                    autoreleasepool {
                        attributedText(from: data, documentType: .html)
                    }
                }
                if let text, !isBlank(text) {
                    return .text(text)
                }
            }
        }

        return nil
    }

    private static func firstBackgroundText<ID: Sendable>(
        from candidates: [ExternalImportContentCandidate<ID>],
        types: [String],
        loadData: (ID) throws -> Data?,
        extract: (Data) -> String?
    ) throws -> String? {
        for preferredType in types {
            for candidate in candidates where matches(type: candidate.type, expected: preferredType) {
                if let text = try autoreleasepool(invoking: { () throws -> String? in
                    guard let data = try loadData(candidate.id), !data.isEmpty else { return nil }
                    guard let extracted = extract(data), !isBlank(extracted) else { return nil }
                    return extracted
                }) {
                    return text
                }
            }
        }
        return nil
    }

    private static func matches(type: String, expected: String) -> Bool {
        type.caseInsensitiveCompare(expected) == .orderedSame
    }

    private static func imagePayload(forType type: String, data: Data) -> Data? {
        guard !data.isEmpty else { return nil }
        if type == "public.png", isPNG(data) {
            return data
        }
        if type == "public.jpeg", isJPEG(data) {
            return data
        }
        return transcodeToPNG(data)
    }

    private static func isPNG(_ data: Data) -> Bool {
        data.starts(with: [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A])
    }

    private static func isJPEG(_ data: Data) -> Bool {
        data.starts(with: [0xFF, 0xD8, 0xFF])
    }

    private static func transcodeToPNG(_ data: Data) -> Data? {
        guard let source = CGImageSourceCreateWithData(data as CFData, nil),
            let image = CGImageSourceCreateImageAtIndex(source, 0, nil)
        else {
            return nil
        }
        let output = NSMutableData()
        guard
            let destination = CGImageDestinationCreateWithData(
                output as CFMutableData,
                UTType.png.identifier as CFString,
                1,
                nil
            )
        else {
            return nil
        }
        CGImageDestinationAddImage(destination, image, nil)
        guard CGImageDestinationFinalize(destination) else {
            return nil
        }
        let png = output as Data
        return isPNG(png) ? png : nil
    }

    private static func attributedText(
        from data: Data,
        documentType: NSAttributedString.DocumentType
    ) -> String? {
        var options: [NSAttributedString.DocumentReadingOptionKey: Any] = [
            .documentType: documentType
        ]
        if documentType == .html {
            options[.characterEncoding] = String.Encoding.utf8.rawValue
        }
        guard
            let attributed = try? NSAttributedString(
                data: data,
                options: options,
                documentAttributes: nil
            )
        else {
            return nil
        }
        return attributed.string
    }

    private static func isBlank(_ text: String) -> Bool {
        text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }
}
