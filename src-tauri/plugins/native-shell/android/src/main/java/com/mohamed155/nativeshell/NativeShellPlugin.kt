package com.mohamed155.nativeshell

import android.app.Activity
import app.tauri.annotation.Command
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.Plugin

// Spec 009, research R9. Called only from the app's own Rust commands.
@TauriPlugin
class NativeShellPlugin(private val activity: Activity) : Plugin(activity) {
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
}
