import Foundation
import Tauri
import UIKit
import WebKit

// Spec 009, research R9. Called only from the app's own Rust commands.
class ExcludeArgs: Decodable {
    let paths: [String]
}

private struct PrintPageLabels: Decodable {
    let prefix: String
    let middle: String
    let suffix: String
}

private struct PrintArgs: Decodable {
    let jobName: String
    let header: String?
    let pageLabels: PrintPageLabels?
}

private final class InvoicePrintPageRenderer: UIPrintPageRenderer {
    private let runningHeader: String?
    private let pageLabels: PrintPageLabels?

    init(header: String?, pageLabels: PrintPageLabels?) {
        self.runningHeader = header
        self.pageLabels = pageLabels
        super.init()
        headerHeight = header == nil ? 0 : 30
        footerHeight = pageLabels == nil ? 0 : 24
    }

    override func drawHeaderForPage(at pageIndex: Int, in headerRect: CGRect) {
        guard let runningHeader else { return }
        draw(runningHeader, in: headerRect, fontSize: 9)
    }

    override func drawFooterForPage(at pageIndex: Int, in footerRect: CGRect) {
        guard let pageLabels else { return }
        let label = "\(pageLabels.prefix)\(pageIndex + 1)\(pageLabels.middle)\(numberOfPages)\(pageLabels.suffix)"
        draw(label, in: footerRect, fontSize: 9)
    }

    private func draw(_ text: String, in rect: CGRect, fontSize: CGFloat) {
        let style = NSMutableParagraphStyle()
        style.alignment = .natural
        (text as NSString).draw(
            in: rect.insetBy(dx: 18, dy: 0),
            withAttributes: [
                .font: UIFont.systemFont(ofSize: fontSize),
                .paragraphStyle: style,
                .foregroundColor: UIColor.darkGray,
            ]
        )
    }
}

// Spec 008 FR-019: asks the print dialog for A4 portrait. It only chooses the default paper; the user can still pick
// another one, and the renderer lays out the page for whichever paper is chosen.
// UIPrintInteractionController holds its delegate weakly, so the plugin keeps a strong reference to this object.
private final class InvoicePrintDelegate: NSObject, UIPrintInteractionControllerDelegate {
    func printInteractionController(
        _ printInteractionController: UIPrintInteractionController,
        choosePaper paperList: [UIPrintPaper]
    ) -> UIPrintPaper {
        UIPrintPaper.bestPaper(forPageSize: CGSize(width: 595.28, height: 841.89), withPapersFrom: paperList)
    }
}

class NativeShellPlugin: Plugin {
    private weak var appView: WKWebView?
    private var printDelegate: InvoicePrintDelegate?

    override func load(webview: WKWebView) {
        appView = webview
    }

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
            try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
            try url.setResourceValues(values)
        }
        invoke.resolve()
    }

    @objc public func printWebview(_ invoke: Invoke) throws {
        let args = try invoke.parseArgs(PrintArgs.self)
        DispatchQueue.main.async {
            guard let webView = self.appView else {
                invoke.reject("Could not find the app WebView for printing")
                return
            }
            let controller = UIPrintInteractionController.shared
            let printInfo = UIPrintInfo(dictionary: nil)
            printInfo.jobName = args.jobName
            printInfo.outputType = .general
            controller.printInfo = printInfo

            let renderer = InvoicePrintPageRenderer(header: args.header, pageLabels: args.pageLabels)
            renderer.addPrintFormatter(webView.viewPrintFormatter(), startingAtPageAt: 0)
            controller.printPageRenderer = renderer
            let delegate = InvoicePrintDelegate()
            self.printDelegate = delegate
            controller.delegate = delegate
            let completion: UIPrintInteractionController.CompletionHandler = { [weak self] _, _, error in
                self?.printDelegate = nil
                if let error {
                    invoke.reject(error.localizedDescription)
                } else {
                    invoke.resolve()
                }
            }
            let presented: Bool
            if webView.traitCollection.userInterfaceIdiom == .pad {
                let anchor = CGRect(x: webView.bounds.midX, y: webView.bounds.midY, width: 1, height: 1)
                presented = controller.present(from: anchor, in: webView, animated: true, completionHandler: completion)
            } else {
                presented = controller.present(animated: true, completionHandler: completion)
            }
            if !presented {
                self.printDelegate = nil
                invoke.reject("Could not present the print dialog")
            }
        }
    }
}

@_cdecl("init_plugin_native_shell")
func initPlugin() -> Plugin {
    return NativeShellPlugin()
}
