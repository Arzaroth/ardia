package com.ardia.android.ui

import com.ardia.design.FaviconAnswer
import com.ardia.design.FaviconPixels
import com.ardia.design.HttpFaviconFetcher
import java.io.File
import java.io.IOException
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.ServerSocket
import java.net.Socket
import java.net.SocketAddress
import java.net.UnknownHostException
import java.nio.file.Files
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.atomic.AtomicInteger
import javax.net.SocketFactory
import kotlin.concurrent.thread
import kotlinx.coroutines.runBlocking
import okhttp3.Cache
import okhttp3.Dns
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PageImageFetchTest {
    private val icon = "icon bytes".toByteArray()
    private val web = LoopbackWeb()

    @After
    fun close() = web.close()

    private fun answer(url: String, cache: Cache? = null): FaviconAnswer =
        runBlocking { HttpFaviconFetcher(names = web.names, sockets = web.sockets, timeoutMillis = 3_000, cache = cache).answer(url) }

    @Test
    fun aPublicIconLoads() {
        web.serve("icons.example/a.png", icon)
        assertArrayEquals(icon, (answer("http://icons.example/a.png") as FaviconAnswer.Found).bytes)
    }

    @Test
    fun aPublicRedirectBetweenPublicHostsLoads() {
        web.redirect("icons.example/moved.png", "http://cdn.example/a.png")
        web.serve("cdn.example/a.png", icon)
        assertArrayEquals(icon, (answer("http://icons.example/moved.png") as FaviconAnswer.Found).bytes)
    }

    @Test
    fun localAddressesAreNeverRequestedInAnySpelling() {
        val hosts = listOf(
            "127.0.0.1", "127.1", "2130706433", "0x7f000001", "0177.0.0.1", "010.0.0.1", "0.0.0.0",
            "10.0.0.5", "172.16.0.1", "192.168.1.1", "100.64.0.1", "169.254.169.254",
            "[::]", "[::1]", "[fe80::1]", "[fd00::1]", "[fd00:ec2::254]",
            "[::ffff:127.0.0.1]", "[::ffff:192.168.1.1]", "[::ffff:a9fe:a9fe]", "[64:ff9b::a00:5]", "[2002:c0a8:101::]",
            "localhost", "router", "printer.local", "nas.lan", "metadata.google.internal",
        )
        for (host in hosts) for (scheme in listOf("http", "https")) {
            assertTrue("$scheme://$host", answer("$scheme://$host/favicon.ico") !is FaviconAnswer.Found)
        }
        assertEquals(emptyList<String>(), web.requested)
        assertEquals(0, web.connections.get())
    }

    @Test
    fun aRedirectToALocalAddressStopsBeforeTheSecondRequest() {
        val targets = listOf("http://192.168.1.1/a", "http://169.254.169.254/a", "http://[::1]/a", "http://[::ffff:10.0.0.5]/a", "http://localhost/a", "http://private.example/a", "file:///etc/hosts")
        for ((index, target) in targets.withIndex()) {
            web.redirect("icons.example/$index", target)
            assertTrue(target, answer("http://icons.example/$index") !is FaviconAnswer.Found)
        }
        assertEquals(targets.indices.map { "icons.example/$it" }, web.requested)
    }

    @Test
    fun aNameWithAnyLocalAnswerIsRefused() {
        for (host in listOf("private.example", "mixed.example", "mapped.example", "unique-local.example")) {
            assertEquals(host, FaviconAnswer.Unreachable, answer("http://$host/a.png"))
        }
        assertEquals(0, web.connections.get())
    }

    @Test
    fun aNameWhoseAnswerTurnsLocalIsCheckedOnEveryConnection() {
        web.serve("turning.example/a.png", icon)
        assertTrue(answer("http://turning.example/a.png") is FaviconAnswer.Found)
        assertEquals(FaviconAnswer.Unreachable, answer("http://turning.example/a.png"))
        assertEquals(1, web.connections.get())
    }

    @Test
    fun anOversizedImageIsDroppedWithAndWithoutADeclaredLength() {
        val limit = HttpFaviconFetcher.MAX_BYTES
        web.serve("icons.example/most", ByteArray(limit))
        web.serve("icons.example/declared", ByteArray(limit + 1))
        web.serve("icons.example/streamed", ByteArray(limit + 1), declaresLength = false)
        assertEquals(limit, (answer("http://icons.example/most") as FaviconAnswer.Found).bytes.size)
        assertEquals(FaviconAnswer.Gone, answer("http://icons.example/declared"))
        assertEquals(FaviconAnswer.Gone, answer("http://icons.example/streamed"))
    }

    @Test
    fun hugeDimensionsAreRefusedBeforeDecoding() {
        assertNotNull(FaviconPixels.sampleFor(FaviconPixels.MAXIMUM_SIDE, FaviconPixels.MAXIMUM_SIDE, 96))
        for ((width, height) in listOf(FaviconPixels.MAXIMUM_SIDE + 1 to 16, 16 to FaviconPixels.MAXIMUM_SIDE + 1, Int.MAX_VALUE to Int.MAX_VALUE, -1 to -1, 0 to 0)) {
            assertNull("$width x $height", FaviconPixels.sampleFor(width, height, 96))
        }
        for (side in listOf(8, 96, 97, 191, 192, 500, 4096)) {
            val sample = FaviconPixels.sampleFor(side, side, 96)!!
            assertTrue("$side", side / sample < 192)
        }
    }

    @Test
    fun aMissingIconIsToldApartFromAnUnreachableOne() {
        web.serve("icons.example/broken", icon, status = "503 Unavailable")
        assertEquals(FaviconAnswer.Gone, answer("http://icons.example/none"))
        assertEquals(FaviconAnswer.Unreachable, answer("http://icons.example/broken"))
        assertEquals(FaviconAnswer.Unreachable, answer("http://unknown.example/a.png"))
    }

    @Test
    fun onlyAFetcherGivenACacheKeepsAnything() {
        val folder = Files.createTempDirectory("icons").toFile()
        try {
            Cache(folder, 1L shl 20).use { cache ->
                web.serve("icons.example/a.png", icon)
                answer("http://icons.example/a.png")
                assertEquals(0, cache.writeSuccessCount())
                repeat(2) { answer("http://icons.example/a.png", cache) }
                assertEquals(1, cache.writeSuccessCount())
                assertEquals(1, cache.hitCount())
                answer("http://icons.example/a.png")
                assertEquals(3, web.requested.size)
            }
        } finally {
            folder.deleteRecursively()
        }
    }

    @Test
    fun privateAndRegularImagesNeverShareACache() {
        val source = File("src/main/kotlin/com/ardia/android/ui/Pieces.kt").readText().substringAfter("object FaviconCache {").substringBefore("\n}\n")
        assertTrue("private val privately = PageImageCache { HttpFaviconFetcher() }" in source)
        assertTrue("if (isPrivate) privately else regular" in source)
        val ends = File("src/main/kotlin/com/ardia/android/browse/Browser.kt").readText().substringAfter("private fun clearPrivateSession() {").substringBefore("\n    }")
        assertTrue("FaviconCache.privateBrowsingEnded()" in ends)
    }

    @Test
    fun onlyKnownServicesUseAnUncheckedHttpClient() {
        val fixedServices = setOf("chatgpt/ChatGPTHttp.kt", "telemetry/NativeTelemetry.kt", "ui/SearchSheet.kt", "update/ReleaseFetch.kt")
        val root = File("src/main/kotlin/com/ardia/android")
        val clients = Regex("""\bOkHttpClient\b|\bopenConnection\(|\bopenStream\(|\bHttpURLConnection\b""")
        val users = root.walkTopDown().filter { it.extension == "kt" && clients.containsMatchIn(it.readText()) }.map { it.relativeTo(root).invariantSeparatorsPath }.toSet()
        assertEquals("page-chosen addresses go through ResearchFetch or HttpFaviconFetcher", fixedServices, users)
    }
}

private class LoopbackWeb : AutoCloseable {
    private val server = ServerSocket(0, 50, InetAddress.getLoopbackAddress())
    private val replies = ConcurrentHashMap<String, ByteArray>()
    private val turns = AtomicInteger()
    val requested = CopyOnWriteArrayList<String>()
    val connections = AtomicInteger()

    val names = object : Dns {
        override fun lookup(hostname: String): List<InetAddress> = when (hostname) {
            "icons.example", "cdn.example" -> listOf(public)
            "private.example" -> listOf(InetAddress.getByName("10.0.0.5"))
            "mixed.example" -> listOf(public, InetAddress.getByName("127.0.0.1"))
            "mapped.example" -> listOf(InetAddress.getByName("::ffff:192.168.1.1"))
            "unique-local.example" -> listOf(InetAddress.getByName("fd00::1"))
            "turning.example" -> listOf(if (turns.getAndIncrement() == 0) public else InetAddress.getByName("192.168.1.1"))
            else -> throw UnknownHostException(hostname)
        }
    }

    val sockets = object : SocketFactory() {
        override fun createSocket(): Socket = object : Socket() {
            override fun connect(endpoint: SocketAddress, timeout: Int) {
                connections.incrementAndGet()
                super.connect(InetSocketAddress(InetAddress.getLoopbackAddress(), server.localPort), timeout)
            }
        }

        override fun createSocket(host: String, port: Int): Socket = throw UnsupportedOperationException()
        override fun createSocket(host: String, port: Int, localHost: InetAddress, localPort: Int): Socket = throw UnsupportedOperationException()
        override fun createSocket(host: InetAddress, port: Int): Socket = throw UnsupportedOperationException()
        override fun createSocket(address: InetAddress, port: Int, localAddress: InetAddress, localPort: Int): Socket = throw UnsupportedOperationException()
    }

    init {
        thread(isDaemon = true) {
            while (!server.isClosed) {
                val socket = runCatching { server.accept() }.getOrNull() ?: break
                thread(isDaemon = true) { runCatching { answer(socket) } }
            }
        }
    }

    fun serve(address: String, body: ByteArray, status: String = "200 OK", declaresLength: Boolean = true) {
        val length = if (declaresLength) "Content-Length: ${body.size}\r\n" else ""
        replies[address] = "HTTP/1.1 $status\r\nCache-Control: max-age=600\r\n${length}Connection: close\r\n\r\n".toByteArray() + body
    }

    fun redirect(address: String, location: String) {
        replies[address] = "HTTP/1.1 302 Found\r\nLocation: $location\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".toByteArray()
    }

    private fun answer(socket: Socket) = socket.use {
        val reader = it.getInputStream().bufferedReader()
        val path = reader.readLine().split(' ')[1]
        val headers = generateSequence { reader.readLine()?.takeIf(String::isNotEmpty) }.toList()
        val address = headers.first { line -> line.startsWith("Host:", ignoreCase = true) }.substringAfter(':').trim() + path
        requested += address
        it.getOutputStream().write(replies[address] ?: "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".toByteArray())
    }

    override fun close() {
        try {
            server.close()
        } catch (_: IOException) {
        }
    }

    private companion object {
        val public: InetAddress = InetAddress.getByAddress(byteArrayOf(93, 184.toByte(), 216.toByte(), 34))
    }
}
