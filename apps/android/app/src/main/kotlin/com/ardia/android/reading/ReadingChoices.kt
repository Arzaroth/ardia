package com.ardia.android.reading

import android.content.SharedPreferences
import com.ardia.android.core.CoreStore
import com.ardia.mobile.SettingKey
import com.ardia.mobile.SettingValue
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

enum class SummaryWriterChoice(val raw: String) {
    OnDevice("on_device"),
    ChatGPT("chatgpt"),
    ;

    companion object {
        fun of(raw: String?): SummaryWriterChoice = entries.firstOrNull { it.raw == raw } ?: OnDevice
    }
}

enum class ReaderTheme(val raw: String) {
    Light("light"),
    Sepia("sepia"),
    Dark("dark"),
    ;

    companion object {
        fun of(raw: String?): ReaderTheme? = entries.firstOrNull { it.raw == raw }
    }
}

data class ReaderLook(val step: Int, val serif: Boolean, val theme: ReaderTheme?) {
    val bodySize: Float get() = BASE_SIZE * STEPS[clamp(step)]

    val isSmallest: Boolean get() = step <= 0

    val isLargest: Boolean get() = step >= STEPS.lastIndex

    fun shownTheme(systemDark: Boolean): ReaderTheme = theme ?: if (systemDark) ReaderTheme.Dark else ReaderTheme.Light

    companion object {
        val STEPS = listOf(0.8f, 0.9f, 1f, 1.12f, 1.25f, 1.4f, 1.6f)
        const val DEFAULT_STEP = 2
        const val BASE_SIZE = 19f
        const val WORDS_PER_MINUTE = 230.0
        const val TALLEST_LEAD = 0.75f

        fun clamp(step: Int): Int = step.coerceIn(0, STEPS.lastIndex)

        fun readingMinutes(wordCount: Int): Int = maxOf(1, Math.round(wordCount / WORDS_PER_MINUTE).toInt())

        fun source(siteName: String, byline: String?): String? = listOf(siteName, byline.orEmpty()).filter { it.isNotEmpty() }.joinToString(" · ").ifEmpty { null }

        fun leadAspect(width: Int, height: Int): Float? = if (width > 1 && height > 1) maxOf(width.toFloat() / height, TALLEST_LEAD) else null
    }
}

class ReadingChoices(private val store: CoreStore, private val preferences: SharedPreferences) {
    init {
        val old = preferences.all
        if (store.isExplicit(SettingKey.PAGE_SUMMARIES)) {
            if (SUMMARIES in old) preferences.edit().remove(SUMMARIES).apply()
        } else {
            store.setFlag(SettingKey.PAGE_SUMMARIES, old[SUMMARIES] as? Boolean ?: false)
        }
        fun carry(name: String, key: SettingKey, value: SettingValue?) {
            val marker = "$name.carried"
            if (old[marker] == true && store.isExplicit(key)) {
                preferences.edit().remove(name).remove(marker).apply()
            } else if (value != null && store.trySet(key, value)) {
                preferences.edit().putBoolean(marker, true).apply()
            }
        }
        carry(READER_STEP, SettingKey.READER_SIZE_STEP, (old[READER_STEP] as? Number)?.let { SettingValue.Number(it.toDouble()) })
        carry(READER_SERIF, SettingKey.READER_SERIF, (old[READER_SERIF] as? Boolean)?.let { SettingValue.Bool(it) })
        carry(READER_THEME, SettingKey.READER_THEME, (old[READER_THEME] as? String)?.let { SettingValue.Text(it) })
    }

    private val summariesState = MutableStateFlow(store.flag(SettingKey.PAGE_SUMMARIES))
    val summariesOn: StateFlow<Boolean> = summariesState.asStateFlow()

    private val writerState = MutableStateFlow(SummaryWriterChoice.of(preferences.getString(WRITER, null)))
    val writer: StateFlow<SummaryWriterChoice> = writerState.asStateFlow()

    private fun look() = ReaderLook(
        step = ReaderLook.clamp(store.number(SettingKey.READER_SIZE_STEP)?.toInt() ?: ReaderLook.DEFAULT_STEP),
        serif = store.flag(SettingKey.READER_SERIF),
        theme = ReaderTheme.of(store.text(SettingKey.READER_THEME)),
    )

    private val readerLookState = MutableStateFlow(look())
    val readerLook: StateFlow<ReaderLook> = readerLookState.asStateFlow()

    var revision: Long = 0L
        private set

    suspend fun followSettings(closeSummary: () -> Unit) {
        store.settingValues.collect {
            refresh()
            if (!summariesOn.value) closeSummary()
        }
    }

    private fun refresh() {
        val enabled = store.flag(SettingKey.PAGE_SUMMARIES)
        if (summariesState.value != enabled) {
            revision++
            summariesState.value = enabled
        }
        readerLookState.value = look()
    }

    fun turnSummaries(on: Boolean) {
        if (summariesState.value == on) return
        preferences.edit().remove(SUMMARIES).apply()
        store.setFlag(SettingKey.PAGE_SUMMARIES, on)
        refresh()
    }

    fun chooseWriter(choice: SummaryWriterChoice) {
        if (writerState.value == choice) return
        revision++
        writerState.value = choice
        preferences.edit().putString(WRITER, choice.raw).apply()
    }

    fun stepReader(larger: Boolean): Boolean {
        val current = readerLookState.value
        val next = ReaderLook.clamp(current.step + if (larger) 1 else -1)
        if (next == current.step) return false
        store.setNumber(SettingKey.READER_SIZE_STEP, next.toDouble())
        refresh()
        return readerLookState.value != current
    }

    fun chooseReaderSerif(serif: Boolean): Boolean {
        val current = readerLookState.value
        if (current.serif == serif) return false
        store.setFlag(SettingKey.READER_SERIF, serif)
        refresh()
        return readerLookState.value != current
    }

    fun chooseReaderTheme(theme: ReaderTheme): Boolean {
        val current = readerLookState.value
        if (current.theme == theme) return false
        store.setText(SettingKey.READER_THEME, theme.raw)
        refresh()
        return readerLookState.value != current
    }

    companion object {
        const val FILE = "ardia-page-summary"
        const val SUMMARIES = "enabled"
        const val WRITER = "provider"
        const val READER_STEP = "readerStep"
        const val READER_SERIF = "readerSerif"
        const val READER_THEME = "readerTheme"
    }
}
