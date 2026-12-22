package com.ardia.browser

import android.webkit.WebView
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], shadows = [ShadowWebViewFeature::class])
class ShownPageStaysLoadedTest {
    private val engine = DevelopmentWebViewEngine(RuntimeEnvironment.getApplication(), liveLimit = 3)

    private fun setup(id: String) = PageSetup.fresh("https://$id.example/", VisitKind.Typed)

    private fun open(id: String, inBackground: Boolean = false): WebViewPage {
        val page = WebViewPage(id, false, engine, setup(id), null)
        page.webViewFactory = { WebView(it) }
        engine.roster.register(page, id)
        engine.open(id, setup(id), primed = inBackground)
        if (!inBackground) engine.show(id)
        return page
    }

    @Test
    fun goingBackToAnUnloadedTabLoadsItAgain() {
        engine.enterFront()
        val first = open("first")
        for (id in listOf("second", "third", "fourth")) open(id)
        assertFalse(first.isLive)
        engine.show("first")
        assertTrue(first.isLive)
        assertEquals("first", engine.roster.mostRecent)
    }

    @Test
    fun theTabOnScreenStaysLoadedWhenOthersOpenBehindItAndMemoryRunsLow() {
        engine.enterFront()
        val old = open("old")
        open("newer")
        engine.show("old")
        for (index in 1..5) open("behind$index", inBackground = true)
        assertTrue(old.isLive)
        engine.discardBackgroundPages()
        assertTrue(old.isLive)
        assertEquals(listOf("old"), engine.livePageIds)
    }

    @Test
    fun thePageBehindAPeekStaysLoaded() {
        engine.enterFront()
        val source = open("source")
        engine.shownPage.behind = { "source" }
        val peek = open("peek")
        for (index in 1..5) open("behind$index", inBackground = true)
        engine.discardBackgroundPages()
        assertTrue(source.isLive && peek.isLive)
    }
}
