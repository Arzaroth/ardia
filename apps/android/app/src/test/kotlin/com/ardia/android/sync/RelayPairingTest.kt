package com.ardia.android.sync

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class RelayPairingTest {
    @Test
    fun acceptsOnlySixDesktopCodeCharacters() {
        assertEquals("ABC234", SyncLocation.Relay.code(" abc 234 "))
        assertEquals("ZXY987", SyncLocation.Relay.code("zxy-987"))
        for (value in listOf("", "ABC23", "ABC2345", "ABC/23", "ABC12O", "ABC0I2", "ABß23")) {
            assertNull(SyncLocation.Relay.code(value))
        }
        for (character in '!'..'~') {
            val expected = character.uppercaseChar().takeIf { it in "ABCDEFGHJKLMNPQRSTUVWXYZ23456789" }
            assertEquals(expected?.let { "ABC23$it" }, SyncLocation.Relay.code("ABC23$character"))
        }
    }

    @Test
    fun onlyOneTransportCanResumeFromAPairing() {
        val folder = SyncPairing("phone-1", "Phone", "content://tree", "Sync", "Docs", "folder")
        val drive = folder.at(SyncLocation.Drive("account-1"))
        val relay = SyncPairing.relay("phone-2", "Phone")
        for (pairing in listOf(folder, drive, relay)) {
            assertEquals(pairing, SyncPairing.fromJson(JSONObject(pairing.toJson().toString())))
        }
        assertEquals(SyncLocation.Relay, relay.location)
        assertEquals("relay:${SyncLocation.Relay.ORIGIN}", relay.folderIdentity)
        assertNull(SyncPairing.fromJson(relay.toJson().put("treeUri", "content://tree")))
        assertNull(SyncPairing.fromJson(relay.toJson().put("driveAccount", "account-1")))
        assertNull(SyncPairing.fromJson(relay.toJson().put("relay", false)))
    }
}
