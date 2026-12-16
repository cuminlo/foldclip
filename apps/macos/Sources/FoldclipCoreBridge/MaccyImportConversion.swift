import AppKit
import CoreGraphics
import Foundation
import ImageIO
import UniformTypeIdentifiers

extension MaccyImporter {
    private static let plainTextTypes = ["public.utf8-plain-text", "NSStringPboardType"]
    private static let rtfTypes = ["public.rtf", "NSRTFPboardType"]
    private static let htmlTypes = ["public.html", "NSHTMLPboardType"]
    private static let imageTypePriority = [
        "public.png",
        "public.jpeg",
        "public.tiff",
        "public.heic",
        "public.image",
    ]

    // MARK: - Field conversion

    static func coreDataTimestampToUnixMillis(_ value: Double?) -> Int64? {
        guard let value, value.isFinite else { return nil }
        let millis = ((value + 978_307_200.0) * 1_000.0).rounded()
        guard millis.isFinite, millis >= 0, millis <= Double(Int64.max) else { return nil }
        return Int64(millis)
    }

    static func sidecarOption(
        for application: String?,
        applicationNameCache: inout [String: String]
    ) -> SidecarOption {
        guard let sourceApp = application?.trimmingCharacters(in: .whitespacesAndNewlines),
              !sourceApp.isEmpty else {
            return .disabled
        }
        let sourceAppName: String?
        if let cached = applicationNameCache[sourceApp] {
            sourceAppName = cached.isEmpty ? nil : cached
        } else {
            let resolved = WorkspaceApplicationResolver.displayName(forBundleIdentifier: sourceApp)
            applicationNameCache[sourceApp] = resolved ?? ""
            sourceAppName = resolved
        }
        return .enabled(
            ClipOrigin(
                sourceApp: sourceApp,
                sourceAppName: sourceAppName,
                device: nil
            )
        )
    }

    // MARK: - Payload conversion

    static func payload(from contents: [ContentRecord]) -> ExternalImportClipPayload? {
        for preferredType in imageTypePriority {
            for content in contents where matches(type: content.type, expected: preferredType) {
                if let png = imagePayload(forType: preferredType, data: content.value) {
                    return .image(png)
                }
            }
        }
        if let text = textPayload(from: contents) {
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
              let image = CGImageSourceCreateImageAtIndex(source, 0, nil) else {
            return nil
        }
        let output = NSMutableData()
        guard let destination = CGImageDestinationCreateWithData(
            output as CFMutableData,
            UTType.png.identifier as CFString,
            1,
            nil
        ) else {
            return nil
        }
        CGImageDestinationAddImage(destination, image, nil)
        guard CGImageDestinationFinalize(destination) else {
            return nil
        }
        let png = output as Data
        return isPNG(png) ? png : nil
    }

    private static func textPayload(from contents: [ContentRecord]) -> String? {
        for preferredType in plainTextTypes {
            for content in contents where matches(type: content.type, expected: preferredType) {
                if let text = String(data: content.value, encoding: .utf8), !isBlank(text) {
                    return text
                }
            }
        }
        for preferredType in rtfTypes {
            for content in contents where matches(type: content.type, expected: preferredType) {
                if let text = attributedText(from: content.value, documentType: .rtf), !isBlank(text) {
                    return text
                }
            }
        }
        for preferredType in htmlTypes {
            for content in contents where matches(type: content.type, expected: preferredType) {
                if let text = attributedText(from: content.value, documentType: .html), !isBlank(text) {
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
            .documentType: documentType,
        ]
        if documentType == .html {
            options[.characterEncoding] = String.Encoding.utf8.rawValue
        }
        guard let attributed = try? NSAttributedString(
            data: data,
            options: options,
            documentAttributes: nil
        ) else {
            return nil
        }
        return attributed.string
    }

    private static func isBlank(_ text: String) -> Bool {
        text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }
}
