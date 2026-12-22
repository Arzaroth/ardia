package com.ardia.android.film

import androidx.test.platform.app.InstrumentationRegistry
import com.ardia.android.ArdiaRustApp
import com.ardia.android.Launch
import com.ardia.mobile.SettingKey
import kotlinx.coroutines.flow.filterIsInstance
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertTrue
import org.junit.Test

class PrepareApp {
    @Test
    fun turnOnSettings() {
        val instrumentation = InstrumentationRegistry.getInstrumentation()
        val app = instrumentation.targetContext.applicationContext as ArdiaRustApp
        val store = runBlocking { app.launch.filterIsInstance<Launch.Ready>().first() }.browser.store
        for (name in InstrumentationRegistry.getArguments().getString("settings").orEmpty().split(',')) {
            val key = SettingKey.valueOf(name)
            instrumentation.runOnMainSync { store.setFlag(key, true) }
            assertTrue(name, store.flag(key))
        }
        Thread.sleep(500)
    }
}
