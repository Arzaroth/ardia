package com.ardia.android.ui

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue

internal class AddressText(start: String) {
    var typed by mutableStateOf(start)
        private set
    var completion by mutableStateOf("")
        private set
    var preventInline by mutableStateOf(false)
        private set
    var field by mutableStateOf(TextFieldValue(start, TextRange(0, start.length)))
        private set

    fun edit(next: TextFieldValue) {
        if (next.text != field.text) {
            preventInline = next.text.length < typed.length + completion.length && next.text.length <= typed.length
            typed = next.text
            completion = ""
        } else if (completion.isNotEmpty() && next.selection != field.selection) {
            typed = next.text
            completion = ""
        }
        field = next
    }

    fun replace(text: String) {
        typed = text
        completion = ""
        field = TextFieldValue(text, TextRange(text.length))
    }

    fun startScope(from: TextFieldValue = field) = replace("")

    fun complete(query: String, found: String): Boolean {
        if (query != typed) return false
        val shown = if (preventInline || query.endsWith(' ')) "" else found
        val cursorFollowsTyping = field.selection == TextRange(typed.length, typed.length + completion.length)
        if (cursorFollowsTyping && shown != completion) {
            completion = shown
            field = TextFieldValue(query + shown, TextRange(query.length, query.length + shown.length))
        }
        return true
    }
}
