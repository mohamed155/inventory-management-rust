package com.mohamed155.inventorymanagement

import android.os.Bundle
import androidx.activity.enableEdgeToEdge

class MainActivity : TauriActivity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    // The manifest gives this activity the launch screen theme. Switch to the normal theme before the
    // window is built so the launch screen background does not stay behind the web view.
    setTheme(R.style.Theme_inventory_management)
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
  }
}
