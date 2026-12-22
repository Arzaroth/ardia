package com.ardia.android.browse

import android.content.ContextWrapper
import com.ardia.android.ui.FaviconCache
import java.io.File
import java.nio.file.Files
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ExitClearFilesTest {
    private val folder = Files.createTempDirectory("exit").toFile()
    private val context = object : ContextWrapper(null) {
        override fun getFilesDir(): File = folder
        override fun getCacheDir(): File = folder
    }

    @After
    fun remove() {
        folder.deleteRecursively()
    }

    @Test
    fun picturesOfTabsThatAreAlreadyGoneAreDeletedToo() = runBlocking {
        val pictures = TabPictures(context)
        val shots = folder.resolve("pictures")
        for (name in listOf("open.webp", "closed-last-session.webp", "half-written.webp.partial")) shots.resolve(name).writeText("shot")
        assertTrue(pictures.clear())
        assertEquals(emptyList<String>(), shots.list().orEmpty().toList())
    }

    @Test
    fun aPictureThatCannotBeDeletedIsReported() = runBlocking {
        val pictures = TabPictures(context)
        folder.resolve("pictures/stuck.webp/inside").mkdirs()
        assertFalse(pictures.clear())
    }

    @Test
    fun iconsThatCannotBeClearedAreReported() = runBlocking {
        folder.resolve("favicons").writeText("a file where the cache folder belongs")
        FaviconCache.install(context)
        assertFalse(FaviconCache.clear())
    }

    @Test
    fun theLaunchClearKnowsWhereTheIconsAreAndNeverResetsAReturningPerson() {
        val app = File("src/main/kotlin/com/ardia/android/ArdiaRustApp.kt").readText()
        val created = app.substringAfter("override fun onCreate() {").substringBefore("\n    }\n")
        assertTrue(created.indexOf("FaviconCache.install(this)") in 0 until created.indexOf("open()"))
        val clear = File("src/main/kotlin/com/ardia/android/browse/Browser.kt").readText().substringAfter("private suspend fun forgetEverything(): Boolean {").substringBefore("\n    }\n")
        val waits = listOf("pictures.clear()", "clearBrowsingData(").map(clear::indexOf)
        val resets = listOf("surfaceState", "searchState", "libraryState", "settingsState", "archiveState").map { clear.lastIndexOf("$it.value = ") }
        assertTrue(resets.all { it >= 0 } && waits.all { it > resets.max() })
        assertTrue("return tabsGone && picturesGone && dataGone" in clear)
    }
}
