package com.ardia.android.browse

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class PrivateScreenTest {
    @Test
    fun anythingIncognitoOnScreenIsHidden() {
        for (surface in Surface.entries) for (selectedIsPrivate in listOf(false, true)) {
            assertTrue("$surface", PrivateScreen.isShown(surface, selectedIsPrivate, incognito = true))
        }
        assertTrue(PrivateScreen.isShown(Surface.Browsing, selectedIsPrivate = true, incognito = false))
    }

    @Test
    fun regularBrowsingKeepsItsPicture() {
        for (surface in Surface.entries) assertFalse("$surface", PrivateScreen.isShown(surface, selectedIsPrivate = false, incognito = false))
        for (surface in listOf(Surface.Start, Surface.Deck)) assertFalse("$surface", PrivateScreen.isShown(surface, selectedIsPrivate = true, incognito = false))
    }

    @Test
    fun theActivityFollowsItFromTheMomentTheBrowserAttaches() {
        val attach = File("src/main/kotlin/com/ardia/android/MainActivity.kt").readText().substringAfter("private fun attach(ready: Browser) {").substringBefore("\n    }\n")
        val follows = "lifecycleScope.launch { PrivateScreen.shown(ready).collect { PrivateScreen.hideFromRecents(this@MainActivity, it) } }"
        assertEquals(1, attach.split(follows).size - 1)
        assertTrue("it must keep following in the background", attach.indexOf(follows) < attach.indexOf("repeatOnLifecycle"))
    }
}
