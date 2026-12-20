package com.mohamed155.nativeshell

import android.app.Activity
import android.content.Context
import android.print.PrintAttributes
import android.print.PrintManager
import java.lang.ref.WeakReference
import android.webkit.WebView
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.Plugin

// Spec 009, research R9. Called only from the app's own Rust commands.
@TauriPlugin
class NativeShellPlugin(private val activity: Activity) : Plugin(activity) {
    private var appView: WeakReference<WebView>? = null

    override fun load(webView: WebView) {
        appView = WeakReference(webView)
    }

    @InvokeArg
    private class PrintArgs {
        var jobName: String = ""
    }

    // Back from the first screen: leave the app the way the system back button does.
    @Command
    fun leaveApp(invoke: Invoke) {
        activity.moveTaskToBack(true)
        invoke.resolve()
    }

    // The manifest backup rules already keep the data out of Android backups (research R3).
    @Command
    fun excludeFromBackup(invoke: Invoke) {
        invoke.resolve()
    }

    @Command
    fun printWebview(invoke: Invoke) {
        val args = invoke.parseArgs(PrintArgs::class.java)
        activity.runOnUiThread {
            val webView = appView?.get()
            if (webView == null) {
                invoke.reject("Could not find the app WebView for printing")
                return@runOnUiThread
            }
            try {
                val printManager = activity.getSystemService(Context.PRINT_SERVICE) as PrintManager
                printManager.print(
                    args.jobName,
                    webView.createPrintDocumentAdapter(args.jobName),
                    // Spec 008 FR-019 / 009 FR-031: invoices are A4 portrait. Without a media size the
                    // device default (Letter on the emulator) is used, and the `@page` size is not applied.
                    PrintAttributes.Builder()
                        .setMediaSize(PrintAttributes.MediaSize.ISO_A4)
                        .build(),
                )
                invoke.resolve()
            } catch (error: Exception) {
                invoke.reject(error.message ?: "Could not start printing")
            }
        }
    }
}
