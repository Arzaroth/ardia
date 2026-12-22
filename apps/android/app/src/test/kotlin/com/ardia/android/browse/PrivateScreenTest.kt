package com.ardia.android.browse

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class PrivateScreenTest {
    private class Screen(val surface: Surface, val privateTab: Boolean, val incognito: Boolean, val searching: Boolean, val answersPrivately: Boolean) {
        val hidden = PrivateScreen.isShown(surface, privateTab, incognito, searching, answersPrivately)
        override fun toString() = "$surface, private tab $privateTab, incognito $incognito, searching $searching, private answers $answersPrivately"
    }

    private val either = listOf(false, true)
    private val screens = Surface.entries.flatMap { surface ->
        either.flatMap { tab -> either.flatMap { incognito -> either.flatMap { searching -> either.map { Screen(surface, tab, incognito, searching, it) } } } }
    }

    @Test
    fun everythingIncognitoOnScreenIsHidden() {
        assertEquals(48, screens.size)
        for (screen in screens) {
            val showsPrivateTab = screen.surface == Surface.Browsing && screen.privateTab
            val showsPrivateSpace = screen.surface != Surface.Browsing && screen.incognito
            val showsPrivateSearch = screen.searching && screen.incognito
            assertEquals("$screen", showsPrivateTab || showsPrivateSpace || showsPrivateSearch || screen.answersPrivately, screen.hidden)
        }
    }

    @Test
    fun closingAnIncognitoSearchOverARegularTabBringsItsPictureBack() {
        assertTrue(Screen(Surface.Browsing, privateTab = false, incognito = true, searching = true, answersPrivately = false).hidden)
        assertFalse(Screen(Surface.Browsing, privateTab = false, incognito = true, searching = false, answersPrivately = false).hidden)
    }

    @Test
    fun theActivityFollowsItFromTheMomentTheBrowserAttaches() {
        val attach = File("src/main/kotlin/com/ardia/android/MainActivity.kt").readText().substringAfter("private fun attach(ready: Browser) {").substringBefore("\n    }\n")
        val follows = "lifecycleScope.launch { PrivateScreen.shown(ready).collect { PrivateScreen.hideFromRecents(this@MainActivity, it) } }"
        assertEquals(1, attach.split(follows).size - 1)
        assertTrue("it must keep following in the background", attach.indexOf(follows) < attach.indexOf("repeatOnLifecycle"))
    }
}
