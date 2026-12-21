package com.ardia.android.sync

import com.ardia.mobile.SyncFolder

interface SyncTransport : SyncFolder {
    val accessLost: Boolean

    fun resume()

    fun cancelAll()

    fun hasAccess(): Boolean
}

sealed interface SyncLocation {
    val identity: String
    val name: String

    data object Relay : SyncLocation {
        const val ORIGIN = "https://sync.ardia.dev"
        override val identity: String get() = "relay:$ORIGIN"
        override val name: String get() = "Ardia Sync"

        fun code(input: String): String? {
            val code = input.filterNot { it.isWhitespace() || it == '-' }
            if (code.length != 6 || code.any { it.code > 127 }) return null
            return code.uppercase().takeIf { value -> value.all { it in "ABCDEFGHJKLMNPQRSTUVWXYZ23456789" } }
        }
    }

    sealed interface External : SyncLocation

    data class Folder(val place: SyncFolderPlace) : External {
        override val identity: String get() = place.identity
        override val name: String get() = place.name
    }

    data class Drive(val account: String) : External {
        override val identity: String get() = "drive:$account"
        override val name: String get() = NAME

        companion object {
            const val NAME = "Google Drive"
        }
    }
}
