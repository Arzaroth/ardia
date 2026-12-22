package com.ardia.android.ui

import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.TextFieldValue
import com.ardia.android.theme.MaterialType

@Composable
internal fun AddressField(address: AddressText, onEdit: (TextFieldValue) -> Unit, onGo: () -> Unit, modifier: Modifier = Modifier) {
    val scheme = MaterialTheme.colorScheme
    BasicTextField(
        value = address.field,
        onValueChange = onEdit,
        singleLine = true,
        textStyle = MaterialType.bodyLarge.copy(color = scheme.onSurface),
        cursorBrush = SolidColor(scheme.secondary),
        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, imeAction = ImeAction.Go, autoCorrectEnabled = false),
        keyboardActions = KeyboardActions(onGo = { onGo() }),
        modifier = modifier.semantics { contentDescription = "Address" },
    )
}
