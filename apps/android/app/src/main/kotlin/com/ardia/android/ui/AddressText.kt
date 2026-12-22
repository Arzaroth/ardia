package com.ardia.android.ui

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.coerceIn
import androidx.compose.ui.text.input.TextFieldValue

internal class AddressText(start: String) {
    var field by mutableStateOf(TextFieldValue(start, TextRange(0, start.length)))
        private set
    var scopeKeyword by mutableStateOf("")
        private set
    var completion by mutableStateOf("")
        private set
    var preventInline by mutableStateOf(false)
        private set

    val typed get() = field.text.removePrefix(scopeKeyword)
    val entered get() = typed + completion
    val typedSelection get() = field.selection.let { TextRange((it.start - scopeKeyword.length).coerceAtLeast(0), (it.end - scopeKeyword.length).coerceAtLeast(0)) }

    fun edit(next: TextFieldValue) {
        if (completion.isNotEmpty() && next.text == field.text.dropLast(1)) {
            completion = ""
            preventInline = true
            return
        }
        if (next.text != field.text) {
            preventInline = next.text.length < field.text.length + completion.length && next.text.length <= field.text.length
        }
        if (next.text != field.text || next.selection != field.selection) completion = ""
        if (!next.text.startsWith(scopeKeyword)) scopeKeyword = ""
        field = next.copy(selection = next.selection.coerceIn(scopeKeyword.length, next.text.length))
    }

    fun replace(text: String) {
        scopeKeyword = ""
        completion = ""
        field = TextFieldValue(text, TextRange(text.length))
    }

    fun startScope(from: TextFieldValue = field) {
        scopeKeyword = from.text
        completion = ""
        field = from.copy(selection = TextRange(from.text.length))
    }

    fun complete(query: String, found: String): Boolean {
        if (query != typed) return false
        val cursorAtEnd = field.selection == TextRange(field.text.length)
        completion = if (!cursorAtEnd || preventInline || query.endsWith(' ')) "" else found
        return true
    }
}
