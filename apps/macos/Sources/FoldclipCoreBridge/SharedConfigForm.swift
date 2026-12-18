import Foundation

/// One numeric field of `config.toml` (`SyncConfig`) as edited in Preferences.
public enum SharedConfigField: String, CaseIterable, Hashable, Sendable {
    case defaultVisibleHistory
    case foldGroupSize
    case maxItems
    case maxAgeDays
    case maxImageSizeMb
    case maxTextSizeMb

    /// `history.max_items` and `history.max_age_days` use `0` for "unlimited".
    public var allowsZero: Bool {
        self == .maxItems || self == .maxAgeDays
    }

    /// Largest value the form accepts. The core only rejects zero, so this bound keeps a typo
    /// from turning into a multi-gigabyte allowance or an unbounded retention window.
    public var upperBound: UInt32 {
        switch self {
        case .defaultVisibleHistory, .foldGroupSize, .maxItems: 100_000
        case .maxAgeDays: 36_500
        case .maxImageSizeMb, .maxTextSizeMb: 1_024
        }
    }

    public var title: String {
        switch self {
        case .defaultVisibleHistory: "默认展示历史条目数"
        case .foldGroupSize: "每个折叠组条目数"
        case .maxItems: "历史条目保留上限"
        case .maxAgeDays: "历史条目保留天数"
        case .maxImageSizeMb: "单张图片体积上限"
        case .maxTextSizeMb: "单条文本体积上限"
        }
    }

    public var unitLabel: String {
        switch self {
        case .defaultVisibleHistory, .foldGroupSize, .maxItems: "条"
        case .maxAgeDays: "天"
        case .maxImageSizeMb, .maxTextSizeMb: "MB"
        }
    }
}

public struct SharedConfigFormError: Error, Equatable, LocalizedError, Sendable {
    public enum Reason: Equatable, Sendable {
        case notAnInteger
        case mustBePositive
        case tooLarge
    }

    public let field: SharedConfigField
    public let reason: Reason

    public init(field: SharedConfigField, reason: Reason) {
        self.field = field
        self.reason = reason
    }

    public var errorDescription: String? {
        switch reason {
        case .notAnInteger: "\(field.title)必须为整数。"
        case .mustBePositive: "\(field.title)必须大于或等于 1。"
        case .tooLarge: "\(field.title)不能超过 \(field.upperBound)。"
        }
    }
}

/// Text-backed editing state for the numeric fields of `config.toml`. Validation mirrors the
/// core (`history.max_items` and `history.max_age_days` accept `0` for unlimited; every other
/// limit must be positive) so the form can refuse input before it reaches
/// `CoreEngine.updateConfig`.
public struct SharedConfigForm: Equatable, Sendable {
    public var defaultVisibleHistory = ""
    public var foldGroupSize = ""
    public var maxItems = ""
    public var maxAgeDays = ""
    public var maxImageSizeMb = ""
    public var maxTextSizeMb = ""
    public var moveToTopOnPaste = true

    public init() {}

    public init(config: SyncConfig) {
        defaultVisibleHistory = String(config.display.defaultVisibleHistory)
        foldGroupSize = String(config.display.foldGroupSize)
        maxItems = String(config.history.maxItems)
        maxAgeDays = String(config.history.maxAgeDays)
        maxImageSizeMb = String(config.history.maxImageSizeMb)
        maxTextSizeMb = String(config.history.maxTextSizeMb)
        moveToTopOnPaste = config.history.moveToTopOnPaste
    }

    public subscript(field: SharedConfigField) -> String {
        get {
            switch field {
            case .defaultVisibleHistory: defaultVisibleHistory
            case .foldGroupSize: foldGroupSize
            case .maxItems: maxItems
            case .maxAgeDays: maxAgeDays
            case .maxImageSizeMb: maxImageSizeMb
            case .maxTextSizeMb: maxTextSizeMb
            }
        }
        set {
            switch field {
            case .defaultVisibleHistory: defaultVisibleHistory = newValue
            case .foldGroupSize: foldGroupSize = newValue
            case .maxItems: maxItems = newValue
            case .maxAgeDays: maxAgeDays = newValue
            case .maxImageSizeMb: maxImageSizeMb = newValue
            case .maxTextSizeMb: maxTextSizeMb = newValue
            }
        }
    }

    public func validatedValue(for field: SharedConfigField) throws -> UInt32 {
        let text = self[field].trimmingCharacters(in: .whitespacesAndNewlines)
        guard let value = UInt32(text) else {
            throw SharedConfigFormError(field: field, reason: .notAnInteger)
        }
        if value == 0, !field.allowsZero {
            throw SharedConfigFormError(field: field, reason: .mustBePositive)
        }
        if value > field.upperBound {
            throw SharedConfigFormError(field: field, reason: .tooLarge)
        }
        return value
    }

    /// Every field that currently fails validation, keyed by field.
    public var issues: [SharedConfigField: SharedConfigFormError.Reason] {
        var issues: [SharedConfigField: SharedConfigFormError.Reason] = [:]
        for field in SharedConfigField.allCases {
            do {
                _ = try validatedValue(for: field)
            } catch let error as SharedConfigFormError {
                issues[field] = error.reason
            } catch {
                // `validatedValue` only throws `SharedConfigFormError`.
            }
        }
        return issues
    }

    public var isValid: Bool {
        issues.isEmpty
    }

    /// The edited values as a `SyncConfig`, keeping the schema version from `base`.
    public func syncConfig(base: SyncConfig) throws -> SyncConfig {
        SyncConfig(
            schema: base.schema,
            history: HistoryConfig(
                maxItems: try validatedValue(for: .maxItems),
                maxAgeDays: try validatedValue(for: .maxAgeDays),
                maxImageSizeMb: try validatedValue(for: .maxImageSizeMb),
                maxTextSizeMb: try validatedValue(for: .maxTextSizeMb),
                moveToTopOnPaste: moveToTopOnPaste
            ),
            display: DisplayConfig(
                defaultVisibleHistory: try validatedValue(for: .defaultVisibleHistory),
                foldGroupSize: try validatedValue(for: .foldGroupSize)
            )
        )
    }
}

/// Ignore-rule templates for the sync tool that moves the Sync Folder between devices
/// (docs/storage-protocol.md §5). Copied from Preferences, never written by the Swift side.
public enum SyncIgnoreTemplates {
    /// Same content the core seeds into a fresh Sync Folder's `.gitignore`.
    public static let gitignore = """
    .foldclip-tmp-*
    .DS_Store
    ._*
    Thumbs.db
    desktop.ini
    .stfolder/
    .syncthing.*.tmp
    """

    /// Syncthing: keep the marker folder, temp files and conflict copies off every device.
    public static let stignore = """
    (?d).stfolder/
    (?d).foldclip-tmp-*
    (?d).DS_Store
    (?d).stversions/
    **.sync-conflict-*
    """
}
