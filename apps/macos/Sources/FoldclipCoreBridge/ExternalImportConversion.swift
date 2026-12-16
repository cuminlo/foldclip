import AppKit
import CoreGraphics
import Foundation
import ImageIO
import UniformTypeIdentifiers

/// Pasteboard type catalogs for external importers. The payload conversion algorithm is shared;
/// only the supported type identifiers differ between importers.
struct ExternalImportPayloadTypes {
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

protocol ExternalImportContentRecord {
    var type: String { get }
    var value: Data { get }
}

enum ExternalImportConversion {
    static func payload<C: ExternalImportContentRecord>(
        from contents: [C],
        types: ExternalImportPayloadTypes
    ) -> ExternalImportClipPayload? {
        for preferredType in types.imagePriority {
            for content in contents where matches(type: content.type, expected: preferredType) {
                if let png = imagePayload(forType: preferredType, data: content.value) {
                    return .image(png)
                }
            }
        }
        if let text = textPayload(from: contents, types: types) {
            return .text(text)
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

    private static func textPayload<C: ExternalImportContentRecord>(
        from contents: [C],
        types: ExternalImportPayloadTypes
    ) -> String? {
        for preferredType in types.plainText {
            for content in contents where matches(type: content.type, expected: preferredType) {
                if let text = String(data: content.value, encoding: .utf8), !isBlank(text) {
                    return text
                }
            }
        }
        for preferredType in types.rtf {
            for content in contents where matches(type: content.type, expected: preferredType) {
                if let text = attributedText(from: content.value, documentType: .rtf),
                    !isBlank(text)
                {
                    return text
                }
            }
        }
        for preferredType in types.rtfd {
            for content in contents where matches(type: content.type, expected: preferredType) {
                if let text = attributedText(from: content.value, documentType: .rtfd),
                    !isBlank(text)
                {
                    return text
                }
            }
        }
        for preferredType in types.html {
            for content in contents where matches(type: content.type, expected: preferredType) {
                if let text = attributedText(from: content.value, documentType: .html),
                    !isBlank(text)
                {
                    return text
                }
            }
        }
        return nil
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
