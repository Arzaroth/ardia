package com.ardia.sync

import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Test

class RelayPullCursorTest {
    @Test
    fun pushDoesNotSkipInterveningRemoteUpload() {
        MockWebServer().use { server ->
            server.enqueue(MockResponse().setBody("""{"ops":[{"file_id":"one","server_seq":1,"inline_b64":"AQ=="}]}"""))
            server.enqueue(MockResponse().setBody("""{"server_seq":3}"""))
            server.enqueue(MockResponse().setBody("""{"ops":[{"file_id":"two","server_seq":2,"inline_b64":"Ag=="},{"file_id":"three","server_seq":3}]}"""))
            server.start()
            val relay = RelaySyncClient(server.url("/").toString(), "chain", "phone", ByteArray(32) { 3 })
            assertEquals(listOf("one"), relay.pull("scope").present)
            relay.push("scope", "three", byteArrayOf(3))
            val next = relay.pull("scope", setOf("three"))
            server.takeRequest()
            assertEquals("1", server.takeRequest().getHeader("x-ardia-cursor-seq"))
            assertEquals("1", server.takeRequest().requestUrl?.queryParameter("since"))
            assertEquals(listOf("one", "two", "three"), next.present)
            assertArrayEquals(byteArrayOf(2), next.items.single().bytes)
        }
    }
}
