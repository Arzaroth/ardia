package com.ardia.android.reading

import com.ardia.android.chatgpt.ChatGPTAccount
import com.ardia.android.chatgpt.ChatGPTLoopback
import com.ardia.android.core.CoreStore
import com.ardia.android.core.ExpoDatabase
import com.ardia.android.core.ExpoUpgradeReport
import com.ardia.android.testing.MemorySharedPreferences
import com.ardia.chatgpt.ChatGPTFailure
import com.ardia.chatgpt.LoopbackRequest
import com.ardia.mobile.Core
import com.ardia.mobile.CoreConfig
import com.ardia.mobile.SettingKey
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class ReaderLookTest {
    @get:Rule
    val folder = TemporaryFolder()

    private fun withStore(test: suspend CoroutineScope.(CoreStore) -> Unit) = runBlocking {
        val core = Core.open(CoreConfig(dataDir = folder.newFolder().path, appGroupDir = null, legacyExpoDb = null, workerThreads = 2u, checkIntegrity = false))
        try {
            test(CoreStore(core, this, ExpoUpgradeReport(ExpoDatabase.NoExpoData, 0, 0)))
        } finally {
            core.shutdown()
        }
    }

    @Test
    fun startsLikeExpoReader() = withStore { store ->
        val choices = ReadingChoices(store, MemorySharedPreferences())
        assertFalse(choices.summariesOn.value)
        assertTrue(store.isExplicit(SettingKey.PAGE_SUMMARIES))
        val look = choices.readerLook.value
        assertEquals(ReaderLook.DEFAULT_STEP, look.step)
        assertTrue(look.serif)
        assertNull(look.theme)
        assertEquals(19f, look.bodySize, 0.001f)
        assertEquals(ReaderTheme.Dark, look.shownTheme(systemDark = true))
        assertEquals(ReaderTheme.Light, look.shownTheme(systemDark = false))
    }

    @Test
    fun stepsStopAtTheEndsAndPersist() = withStore { store ->
        val choices = ReadingChoices(store, MemorySharedPreferences())
        repeat(10) { choices.stepReader(larger = true) }
        assertTrue(choices.readerLook.value.isLargest)
        assertEquals(19f * 1.6f, choices.readerLook.value.bodySize, 0.001f)
        assertFalse(choices.stepReader(larger = true))
        assertTrue(choices.chooseReaderTheme(ReaderTheme.Sepia))
        assertTrue(choices.chooseReaderSerif(false))
        val reopened = ReadingChoices(store, MemorySharedPreferences()).readerLook.value
        assertEquals(ReaderLook.STEPS.lastIndex, reopened.step)
        assertEquals(ReaderTheme.Sepia, reopened.theme)
        assertFalse(reopened.serif)
    }

    @Test
    fun carriesLocalChoicesOnceAndFollowsCoreChanges() = withStore { store ->
        store.setNumber(SettingKey.READER_SIZE_STEP, 4.0)
        store.setText(SettingKey.READER_THEME, "sepia")
        val local = MemorySharedPreferences()
        local.edit().putBoolean("enabled", true).putString("provider", "chatgpt")
            .putFloat("readerStep", 5f).putBoolean("readerSerif", false).putString("readerTheme", "dark")
            .putBoolean("readerSerif.carried", true).apply()
        val choices = ReadingChoices(store, local)
        assertEquals(ReaderLook(5, false, ReaderTheme.Dark), choices.readerLook.value)
        assertTrue(choices.summariesOn.value)
        assertTrue(store.isExplicit(SettingKey.PAGE_SUMMARIES))
        assertEquals(SummaryWriterChoice.ChatGPT, choices.writer.value)
        assertTrue(local.contains("enabled"))
        assertEquals(5f, local.all["readerStep"])
        assertEquals("dark", local.all["readerTheme"])
        val watch = launch(start = CoroutineStart.UNDISPATCHED) { choices.followSettings {} }
        try {
            store.setText(SettingKey.READER_THEME, "light")
            store.setFlag(SettingKey.PAGE_SUMMARIES, false)
            withTimeout(5_000) {
                choices.readerLook.first { it.theme == ReaderTheme.Light }
                choices.summariesOn.first { !it }
            }
            assertEquals(1L, choices.revision)
            val reopened = ReadingChoices(store, local)
            assertFalse(reopened.summariesOn.value)
            assertEquals(ReaderTheme.Light, reopened.readerLook.value.theme)
            assertEquals(mapOf("provider" to "chatgpt"), local.all)
        } finally {
            watch.cancelAndJoin()
        }
    }

    @Test
    fun turningSummariesOffRetiresTheLegacyOptIn() = withStore { store ->
        val local = MemorySharedPreferences()
        local.edit().putBoolean("enabled", true).apply()
        val choices = ReadingChoices(store, local)
        assertTrue(choices.summariesOn.value)
        choices.turnSummaries(false)
        assertFalse(local.contains("enabled"))
        assertFalse(choices.summariesOn.value)
    }

    @Test
    fun headerMatchesExpo() {
        assertEquals(1, ReaderLook.readingMinutes(0))
        assertEquals(4, ReaderLook.readingMinutes(1000))
        assertEquals("Site · Ada", ReaderLook.source("Site", "Ada"))
        assertEquals("Site", ReaderLook.source("Site", null))
        assertNull(ReaderLook.source("", null))
        assertEquals(0.75f, ReaderLook.leadAspect(100, 400)!!, 0.001f)
        assertEquals(2f, ReaderLook.leadAspect(800, 400)!!, 0.001f)
        assertNull(ReaderLook.leadAspect(1, 400))
    }

    @Test
    fun signInReturnsToThisAppNotExpo() {
        val finished = String(ChatGPTLoopback.response(LoopbackRequest.Reply.Finish(LoopbackRequest.Outcome.Incomplete), ChatGPTLoopback.RETURN_URL))
        assertTrue(finished.startsWith("HTTP/1.1 302 Found\r\n"))
        assertTrue(finished.contains("Location: ardiarust-chatgpt://signed-in\r\n"))
        assertFalse(finished.contains("ardia-chatgpt://"))
        assertTrue(String(ChatGPTLoopback.response(LoopbackRequest.Reply.NotFound, ChatGPTLoopback.RETURN_URL)).startsWith("HTTP/1.1 404"))
    }

    @Test
    fun failuresReportAsFixedWords() {
        assertEquals("usage_limit", ChatGPTAccount.failureKind(ChatGPTFailure.UsageLimit))
        assertEquals("rejected", ChatGPTAccount.failureKind(ChatGPTFailure.Rejected(401)))
        assertEquals("cancelled", ChatGPTAccount.failureKind(ChatGPTFailure.Cancelled))
    }
}
