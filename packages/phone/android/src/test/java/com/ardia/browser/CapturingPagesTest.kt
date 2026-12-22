package com.ardia.browser

import android.net.Uri
import android.webkit.PermissionRequest
import android.webkit.WebView
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class CapturingPagesTest {
    private class MicrophoneRequest : PermissionRequest() {
        override fun getOrigin(): Uri = Uri.parse("https://call.example")
        override fun getResources(): Array<String> = arrayOf(RESOURCE_AUDIO_CAPTURE)
        override fun grant(resources: Array<String>) = Unit
        override fun deny() = Unit
    }

    @Test
    fun aPageCapturesFromTheGrantUntilItsDocumentEnds() {
        val context = RuntimeEnvironment.getApplication()
        val engine = DevelopmentWebViewEngine(context)
        val page = WebViewPage("call", false, engine, PageSetup.fresh("https://call.example/", VisitKind.Typed), null)
        WebViewPage::class.java.getDeclaredField("webView").apply { isAccessible = true }.set(page, WebView(context))
        WebViewPageChromeClient(page).onPermissionRequest(MicrophoneRequest())
        assertEquals(emptySet<String>(), engine.capturing.ids)
        page.request.value?.answer(PageRequest.Answer.Accepted)
        assertEquals(setOf("call"), engine.capturing.ids)
        page.discard()
        assertEquals(emptySet<String>(), engine.capturing.ids)
    }
}
