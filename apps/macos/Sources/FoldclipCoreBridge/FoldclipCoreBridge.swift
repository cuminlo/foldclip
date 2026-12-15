import Foundation

/// Thin Swift-side metadata helper exposing the linked `foldclip-ffi` core version and schema.
///
/// Generated UniFFI symbols from `Generated/foldclip_ffi.swift` are compiled into the same
/// `FoldclipCoreBridge` module and re-exported directly when importing `FoldclipCoreBridge`.
public enum FoldclipBridgeInfo {
    public static var coreVersionString: String {
        coreVersion()
    }

    public static var configSchemaVersion: UInt32 {
        coreConfigSchema()
    }
}
