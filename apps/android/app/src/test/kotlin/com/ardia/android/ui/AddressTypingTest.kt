package com.ardia.android.ui

import android.app.Application
import android.os.Looper
import android.os.SystemClock
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.View
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import android.view.inputmethod.InputMethodManager
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.node.RootForTest
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextRange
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
import org.robolectric.annotation.GraphicsMode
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
                onEdit = { next -> if (SearchScopeRules.keywordBeforeSpace(address.typed, address.typedIn(next)) == "yt") address.startScope(next) else address.edit(next) },
                onGo = {},
                modifier = Modifier.fillMaxWidth().focusRequester(focus),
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

    private fun editableNode(field: View): SemanticsNode {
        fun find(node: SemanticsNode): SemanticsNode? =
            if (SemanticsProperties.EditableText in node.config) node else node.children.firstNotNullOfOrNull(::find)
        return checkNotNull(find((field as RootForTest).semanticsOwner.unmergedRootSemanticsNode))
    }

    private fun asScreenReadersGetIt(): Triple<String, TextRange, String> {
        settle()
        val field = checkNotNull(activity.window.decorView.findFocus())
        val node = editableNode(field)
        val info = checkNotNull(field.accessibilityNodeProvider.createAccessibilityNodeInfo(node.id))
        return Triple(info.text.toString(), node.config[SemanticsProperties.TextSelectionRange], node.config[SemanticsProperties.ContentDescription].single())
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
        assertEquals(Triple("ex", TextRange(2), "Address, suggested: example.com"), asScreenReadersGetIt())
        type("it") {}
        assertEquals(Triple("exit", TextRange(4), "Address"), asScreenReadersGetIt())
    }

    @Test
    fun aScreenReaderGetsASiteSearchWithoutItsHiddenKeyword() {
        openField()
        type("yt cats") {}
        assertEquals(Triple("cats", TextRange(4), "Address"), asScreenReadersGetIt())
    }

    private fun complete(found: String = "ample.com") {
        address.replace("")
        settle()
        type("ex") {}
        assertTrue(address.complete("ex", found))
        settle()
    }

    private fun press(key: Int, meta: Int = 0) {
        val now = SystemClock.uptimeMillis()
        for (action in listOf(KeyEvent.ACTION_DOWN, KeyEvent.ACTION_UP)) activity.dispatchKeyEvent(KeyEvent(now, now, action, key, 0, meta))
        settle()
    }

    @Test
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun aTapOnTheCompletionAcceptsItAndTypingGoesOnThere() {
        openField()
        val long = "ample.com/" + "a-long-path/".repeat(20)
        complete(long)
        tapLetter(6)
        assertEquals("ex$long", address.field.text)
        assertTrue("cursor ${address.field.selection}", address.field.selection.collapsed && address.field.selection.start in 6..7)
        complete()
        tapLetter(6)
        assertEquals("", address.completion)
        assertEquals("example.com", address.field.text)
        assertTrue("cursor ${address.field.selection}", address.field.selection.collapsed && address.field.selection.start in 6..7)
        address.edit(address.field.copy(selection = TextRange(11)))
        settle()
        type(".au") {}
        assertEquals("example.com.au", address.entered)
    }

    private fun tapLetter(index: Int) {
        val field = checkNotNull(activity.window.decorView.findFocus())
        val node = editableNode(field)
        val layouts = mutableListOf<TextLayoutResult>()
        checkNotNull(node.config[SemanticsActions.GetTextLayoutResult].action).invoke(layouts)
        val at = IntArray(2).also(field::getLocationInWindow)
        val spot = layouts.single().getBoundingBox(index).center + node.positionInRoot + Offset(at[0].toFloat(), at[1].toFloat())
        val down = SystemClock.uptimeMillis()
        for (action in listOf(MotionEvent.ACTION_DOWN, MotionEvent.ACTION_UP)) {
            val touch = MotionEvent.obtain(down, SystemClock.uptimeMillis(), action, spot.x, spot.y, 0)
            activity.dispatchTouchEvent(touch)
            touch.recycle()
            settle()
        }
    }

    @Test
    fun keysDoWithACompletionWhatTheyDidWhenItWasSelectedText() {
        openField()
        val accepting = mapOf(
            KeyEvent.KEYCODE_DPAD_RIGHT to TextRange(11),
            KeyEvent.KEYCODE_MOVE_END to TextRange(11),
            KeyEvent.KEYCODE_DPAD_DOWN to TextRange(11),
            KeyEvent.KEYCODE_DPAD_LEFT to TextRange(2),
            KeyEvent.KEYCODE_MOVE_HOME to TextRange(0),
            KeyEvent.KEYCODE_DPAD_UP to TextRange(0),
        )
        for ((key, cursor) in accepting) {
            complete()
            press(key)
            assertEquals(KeyEvent.keyCodeToString(key), "example.com" to cursor, address.field.text to address.field.selection)
        }
        complete()
        press(KeyEvent.KEYCODE_A, KeyEvent.META_CTRL_ON or KeyEvent.META_CTRL_LEFT_ON)
        assertEquals("example.com" to TextRange(0, 11), address.field.text to address.field.selection)
        for (key in listOf(KeyEvent.KEYCODE_DEL, KeyEvent.KEYCODE_FORWARD_DEL)) {
            complete()
            press(key)
            assertEquals(KeyEvent.keyCodeToString(key), "ex", address.entered)
        }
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
