package com.ardia.android.ui

import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class AddressTextTest {
    private fun AddressText.press(letter: Char) {
        val at = field.selection
        edit(TextFieldValue(field.text.replaceRange(at.min, at.max, letter.toString()), TextRange(at.min + 1)))
    }

    private fun completionFor(query: String) = if ("example.com".startsWith(query)) "example.com".removePrefix(query) else ""

    @Test
    fun lettersTypedDuringALookupAreKeptHoweverLateItsAnswerIs() {
        for (late in 0..11) {
            val text = AddressText("")
            val asked = ArrayDeque<String>()
            for (letter in "example.org") {
                text.press(letter)
                asked += text.typed
                if (asked.size > late) asked.removeFirst().let { text.complete(it, completionFor(it)) }
            }
            while (asked.isNotEmpty()) asked.removeFirst().let { text.complete(it, completionFor(it)) }
            assertEquals("answers $late letters late", "example.org", text.typed)
            assertEquals("answers $late letters late", "example.org", text.field.text)
        }
    }

    @Test
    fun anAnswerForTheCurrentTextCompletesItAndTheNextLetterReplacesTheCompletion() {
        val text = AddressText("")
        text.press('e')
        assertTrue(text.complete("e", "xample.com"))
        assertEquals(TextFieldValue("example.com", TextRange(1, 11)), text.field)
        text.press('x')
        assertEquals("ex", text.field.text)
        assertEquals("ex", text.typed)
    }

    @Test
    fun anAnswerNeverRefillsAClearedField() {
        val text = AddressText("")
        text.press('e')
        text.replace("")
        assertFalse(text.complete("e", "xample.com"))
        assertEquals("", text.field.text)
    }

    @Test
    fun anAnswerLeavesTheCursorWhereItIsInTheMiddleOfAWord() {
        val text = AddressText("")
        text.replace("exmple")
        text.edit(TextFieldValue("exmple", TextRange(2)))
        text.press('a')
        for (found in listOf("", ".com")) {
            assertTrue(text.complete("example", found))
            assertEquals(TextFieldValue("example", TextRange(3)), text.field)
        }
    }

    @Test
    fun theOpenedAddressStaysSelectedSoTypingReplacesIt() {
        val text = AddressText("https://example.com/")
        assertTrue(text.complete("https://example.com/", ""))
        assertEquals(TextRange(0, 20), text.field.selection)
        text.press('a')
        assertEquals("a", text.field.text)
    }

    @Test
    fun deletingTheCompletionDoesNotBringItBack() {
        val text = AddressText("")
        text.press('e')
        text.complete("e", "xample.com")
        text.edit(TextFieldValue("e", TextRange(1)))
        assertTrue(text.complete("e", "xample.com"))
        assertEquals("e", text.field.text)
    }
}
