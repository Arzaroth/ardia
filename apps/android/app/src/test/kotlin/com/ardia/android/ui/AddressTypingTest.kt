package com.ardia.android.ui

import android.app.Application
import android.os.Looper
import android.view.View
import android.view.accessibility.AccessibilityNodeInfo
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import android.view.inputmethod.InputMethodManager
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.node.RootForTest
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import java.time.Duration
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.Implementation
import org.robolectric.annotation.Implements
import org.robolectric.shadows.ShadowInputMethodManager

@Implements(InputMethodManager::class)
class KeyboardConnection : ShadowInputMethodManager() {
    @Implementation
    override fun restartInput(view: View?) {
        restarts++
        current?.closeConnection()
        current = view?.onCreateInputConnection(EditorInfo())
    }

    companion object {
        var restarts = 0
        var current: InputConnection? = null
    }
}

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = Application::class, shadows = [KeyboardConnection::class])
class AddressTypingTest {
    private val address = AddressText("")
    private lateinit var activity: ComponentActivity

    private fun settle() = shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(50))

    private fun openField() {
        KeyboardConnection.restarts = 0
        KeyboardConnection.current = null
        activity = Robolectric.buildActivity(ComponentActivity::class.java).setup().get()
        activity.setContent {
            val focus = remember { FocusRequester() }
            AddressField(
                address,
                onEdit = { next -> if (SearchScopeRules.keywordBeforeSpace(address.typed, next.text) == "yt") address.startScope(next) else address.edit(next) },
                onGo = {},
                modifier = Modifier.focusRequester(focus),
            )
            LaunchedEffect(Unit) { focus.requestFocus() }
        }
        settle()
        if (KeyboardConnection.current == null) {
            KeyboardConnection.current = checkNotNull(activity.window.decorView.findFocus()).onCreateInputConnection(EditorInfo())
        }
        assertNotNull("the field took the keyboard", KeyboardConnection.current)
        KeyboardConnection.restarts = 0
    }

    private fun asScreenReadersGetIt(): AccessibilityNodeInfo {
        settle()
        val field = checkNotNull(activity.window.decorView.findFocus())
        fun find(node: SemanticsNode): SemanticsNode? =
            if (SemanticsProperties.EditableText in node.config) node else node.children.firstNotNullOfOrNull(::find)
        val node = checkNotNull(find((field as RootForTest).semanticsOwner.unmergedRootSemanticsNode))
        return checkNotNull(field.accessibilityNodeProvider.createAccessibilityNodeInfo(node.id))
    }

    private fun type(text: String, whileOnItsWay: () -> Unit) {
        for (letter in text) {
            val sentTo = checkNotNull(KeyboardConnection.current)
            whileOnItsWay()
            settle()
            sentTo.commitText(letter.toString(), 1)
            settle()
        }
    }

    @Test
    fun lettersOnTheirWayWhenACompletionIsShownAllArrive() {
        openField()
        type("example.org") {
            val asked = address.typed
            if (asked.isNotEmpty() && "example.com".startsWith(asked)) assertTrue(address.complete(asked, "example.com".removePrefix(asked)))
        }
        assertEquals("example.org", address.typed)
        assertEquals("keyboard restarts", 0, KeyboardConnection.restarts)
    }

    @Test
    fun aScreenReaderGetsWhatWasTypedAndTheCompletionOnlyAsASuggestion() {
        openField()
        type("ex") {}
        assertTrue(address.complete("ex", "ample.com"))
        val completed = asScreenReadersGetIt()
        assertEquals("ex", completed.text.toString())
        assertEquals(listOf(2, 2), listOf(completed.textSelectionStart, completed.textSelectionEnd))
        assertEquals("Address, suggested: example.com", completed.contentDescription.toString())
        type("it") {}
        val typed = asScreenReadersGetIt()
        assertEquals("exit", typed.text.toString())
        assertEquals("Address", typed.contentDescription.toString())
    }

    @Test
    fun aScreenReaderGetsASiteSearchWithoutItsHiddenKeyword() {
        openField()
        type("yt cats") {}
        val scoped = asScreenReadersGetIt()
        assertEquals("cats", scoped.text.toString())
        assertEquals(listOf(4, 4), listOf(scoped.textSelectionStart, scoped.textSelectionEnd))
    }

    @Test
    fun typingGoesOnAfterBackspaceRemovesACompletion() {
        openField()
        type("ex") {}
        assertTrue(address.complete("ex", "ample.com"))
        settle()
        checkNotNull(KeyboardConnection.current).deleteSurroundingText(1, 0)
        settle()
        assertEquals("ex", address.entered)
        type("it") {}
        assertEquals("exit", address.entered)
    }

    @Test
    fun lettersOnTheirWayWhenAKeywordOpensItsSearchAllArrive() {
        openField()
        type("yt") {}
        val sentTo = checkNotNull(KeyboardConnection.current)
        for (letter in " cats") {
            sentTo.commitText(letter.toString(), 1)
            settle()
        }
        assertEquals("cats", address.typed)
        assertEquals("keyboard restarts", 0, KeyboardConnection.restarts)
    }
}
