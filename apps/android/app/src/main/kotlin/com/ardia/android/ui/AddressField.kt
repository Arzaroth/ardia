package com.ardia.android.ui

import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.waitForUpOrCancellation
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.LocalTextSelectionColors
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isAltPressed
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.isMetaPressed
import androidx.compose.ui.input.key.isShiftPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.PointerInputScope
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.editableText
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.textSelectionRange
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.OffsetMapping
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.input.TransformedText
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.withStyle
import com.ardia.android.theme.MaterialType

internal data class AddressLook(val hidden: Int, val completion: String, val highlight: Color) : VisualTransformation {
    override fun filter(text: AnnotatedString): TransformedText {
        val shown = buildAnnotatedString {
            append(text.subSequence(hidden, text.length))
            withStyle(SpanStyle(background = highlight)) { append(completion) }
        }
        return TransformedText(shown, object : OffsetMapping {
            override fun originalToTransformed(offset: Int): Int = (offset - hidden).coerceAtLeast(0)
            override fun transformedToOriginal(offset: Int): Int = (offset + hidden).coerceAtMost(text.length)
        })
    }
}

private fun AddressText.press(event: KeyEvent): Boolean {
    if (completion.isEmpty() || event.type != KeyEventType.KeyDown) return false
    when {
        event.key == Key.Backspace || event.key == Key.Delete -> refuseCompletion()
        event.key == Key.A && event.isCtrlPressed -> useCompletion(TextRange(0, entered.length))
        event.isCtrlPressed || event.isShiftPressed || event.isAltPressed || event.isMetaPressed -> return false
        event.key == Key.DirectionLeft -> useCompletion(TextRange(typed.length))
        event.key in toStart -> useCompletion(TextRange(0))
        event.key in toEnd -> useCompletion(TextRange(entered.length))
        else -> return false
    }
    return true
}

private val toStart = setOf(Key.MoveHome, Key.DirectionUp, Key.PageUp)
private val toEnd = setOf(Key.DirectionRight, Key.MoveEnd, Key.DirectionDown, Key.PageDown)

private suspend fun PointerInputScope.tapsUseTheCompletion(address: AddressText, layout: () -> TextLayoutResult?) = awaitEachGesture {
    val down = awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
    val up = waitForUpOrCancellation(PointerEventPass.Initial) ?: return@awaitEachGesture
    val shown = layout() ?: return@awaitEachGesture
    val held = up.uptimeMillis - down.uptimeMillis >= viewConfiguration.longPressTimeoutMillis
    val moved = (up.position - down.position).getDistance() > viewConfiguration.touchSlop
    if (address.completion.isEmpty() || held || moved) return@awaitEachGesture
    val scrolled = shown.getCursorRect(address.typed.length).right > size.width
    address.useCompletion(TextRange(if (scrolled) address.entered.length else shown.getOffsetForPosition(up.position)))
    up.consume()
}

@Composable
internal fun AddressField(address: AddressText, onEdit: (TextFieldValue) -> Unit, onGo: () -> Unit, modifier: Modifier = Modifier) {
    val scheme = MaterialTheme.colorScheme
    val layout = remember { arrayOfNulls<TextLayoutResult>(1) }
    BasicTextField(
        value = address.field,
        onValueChange = onEdit,
        singleLine = true,
        textStyle = MaterialType.bodyLarge.copy(color = scheme.onSurface),
        cursorBrush = SolidColor(if (address.completion.isEmpty()) scheme.secondary else Color.Transparent),
        onTextLayout = { layout[0] = it },
        visualTransformation = AddressLook(address.hidden.length, address.completion, LocalTextSelectionColors.current.backgroundColor),
        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, imeAction = ImeAction.Go, autoCorrectEnabled = false),
        keyboardActions = KeyboardActions(onGo = { onGo() }),
        modifier = modifier
            .onPreviewKeyEvent(address::press)
            .pointerInput(address) { tapsUseTheCompletion(address) { layout[0] } }
            .semantics {
                contentDescription = if (address.completion.isEmpty()) "Address" else "Address, suggested: ${address.entered}"
                editableText = AnnotatedString(address.typed)
                textSelectionRange = address.typedSelection
            },
    )
}
