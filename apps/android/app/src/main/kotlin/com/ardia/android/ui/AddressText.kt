package com.ardia.android.ui

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.coerceIn
import androidx.compose.ui.text.input.TextFieldValue
import java.text.BreakIterator

internal class AddressText(start: String) {
    var field by mutableStateOf(TextFieldValue(start, TextRange(0, start.length)))
        private set
    var hidden by mutableStateOf("")
        private set
    var scoped by mutableStateOf(false)
        private set
    var completion by mutableStateOf("")
        private set
    var preventInline by mutableStateOf(false)
        private set

    val typed get() = field.text.removePrefix(hidden)
    val entered get() = typed + completion
    val typedSelection get() = field.selection.let { TextRange((it.start - hidden.length).coerceAtLeast(0), (it.end - hidden.length).coerceAtLeast(0)) }

    fun typedIn(next: TextFieldValue): String = next.text.removePrefix(hidden.commonPrefixWith(next.text))

    fun edit(next: TextFieldValue) {
        if (completion.isNotEmpty() && lostItsLastLetter(next.text)) {
            refuseCompletion()
            return
        }
        if (next.text != field.text) {
            preventInline = next.text.length < field.text.length + completion.length && next.text.length <= field.text.length
        }
        if (next.text != field.text || next.selection != field.selection) completion = ""
        if (!next.text.startsWith(hidden)) {
            hidden = hidden.commonPrefixWith(next.text)
            scoped = false
        }
        field = next.copy(selection = next.selection.coerceIn(hidden.length, next.text.length))
    }

    fun replace(text: String) = write(text, TextRange(text.length))

    fun useCompletion(cursor: TextRange) = write(entered, cursor.coerceIn(0, entered.length))

    fun refuseCompletion() {
        completion = ""
        preventInline = true
    }

    fun startScope(from: TextFieldValue = field) {
        hidden = from.text
        scoped = true
        completion = ""
        field = from.copy(selection = TextRange(from.text.length))
    }

    fun endScope() {
        scoped = false
    }

    fun complete(query: String, found: String): Boolean {
        if (query != typed) return false
        val cursorAtEnd = field.selection == TextRange(field.text.length)
        completion = if (!cursorAtEnd || preventInline || query.endsWith(' ')) "" else found
        return true
    }

    private fun write(text: String, cursor: TextRange) {
        hidden = ""
        scoped = false
        completion = ""
        field = TextFieldValue(text, cursor)
    }

    private fun lostItsLastLetter(next: String): Boolean {
        val text = field.text
        if (text.isEmpty() || !text.startsWith(next)) return false
        val letterStart = BreakIterator.getCharacterInstance().run {
            setText(text)
            last()
            previous()
        }
        return next.length in setOf(text.length - 1, text.offsetByCodePoints(text.length, -1), letterStart)
    }
}
