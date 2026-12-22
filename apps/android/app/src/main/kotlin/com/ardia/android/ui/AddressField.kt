package com.ardia.android.ui

import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.LocalTextSelectionColors
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.editableText
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.textSelectionRange
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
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

@Composable
internal fun AddressField(address: AddressText, onEdit: (TextFieldValue) -> Unit, onGo: () -> Unit, modifier: Modifier = Modifier) {
    val scheme = MaterialTheme.colorScheme
    BasicTextField(
        value = address.field,
        onValueChange = onEdit,
        singleLine = true,
        textStyle = MaterialType.bodyLarge.copy(color = scheme.onSurface),
        cursorBrush = SolidColor(scheme.secondary),
        visualTransformation = AddressLook(address.scopeKeyword.length, address.completion, LocalTextSelectionColors.current.backgroundColor),
        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, imeAction = ImeAction.Go, autoCorrectEnabled = false),
        keyboardActions = KeyboardActions(onGo = { onGo() }),
        modifier = modifier.semantics {
            contentDescription = if (address.completion.isEmpty()) "Address" else "Address, suggested: ${address.entered}"
            editableText = AnnotatedString(address.typed)
            textSelectionRange = address.typedSelection
        },
    )
}
