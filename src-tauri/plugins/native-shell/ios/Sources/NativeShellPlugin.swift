import Foundation
import Tauri
import UIKit

// Spec 009, research R9. Called only from the app's own Rust commands.
class ExcludeArgs: Decodable {
    let paths: [String]
}

class NativeShellPlugin: Plugin {
    // Android only: iOS apps cannot leave themselves.
    @objc public func leaveApp(_ invoke: Invoke) throws {
        invoke.resolve()
    }

    // FR-005: keep the database, the safety copy and the WebView storage out of iCloud and device backups.
    @objc public func excludeFromBackup(_ invoke: Invoke) throws {
        let args = try invoke.parseArgs(ExcludeArgs.self)
        for path in args.paths {
            var url = URL(fileURLWithPath: path)
            var values = URLResourceValues()
            values.isExcludedFromBackup = true
            try? url.setResourceValues(values)
        }
        invoke.resolve()
    }
}

@_cdecl("init_plugin_native_shell")
func initPlugin() -> Plugin {
    return NativeShellPlugin()
}
