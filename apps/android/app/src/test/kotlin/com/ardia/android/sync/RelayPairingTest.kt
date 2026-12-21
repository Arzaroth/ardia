package com.ardia.android.sync

import com.ardia.mobile.LocalFile
import com.ardia.mobile.syncStoreAt
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertArrayEquals
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class RelayPairingTest {
    @get:Rule
    val directory = TemporaryFolder()

    @Test
    fun stopPersistsBeforeLeaveAndRestartsFailedCleanupWithoutKeys() = runBlocking {
        val folder = SyncPairing("folder", "Phone", "content://tree", "Sync", "Docs", "folder")
        assertTrue(SyncStopping.record(folder, directory.root))
        val store = SyncPairingStore(directory.root)
        val relay = SyncPairing.relay("phone", "Phone")
        assertTrue(store.save(relay))
        val files = syncStoreAt(directory.newFolder("relay-state").absolutePath)
        val history = "pending history".toByteArray()
        LocalFile.entries.forEach { files.write(it, history) }
        var leaves = 0
        var deletions = 0
        for (attempt in 1..4) {
            val restarted = SyncPairingStore(directory.root)
            val current = requireNotNull(restarted.load())
            val result = runCatching {
                restarted.stopRelay(
                    current,
                    saved = { assertEquals(it, store.load()) },
                    leave = {
                        assertEquals(relay.copy(relayStop = RelayStop.PENDING), store.load())
                        leaves++
                        if (attempt == 2) throw java.io.IOException()
                        attempt >= 3
                    },
                    files = { files },
                    deleteKeys = {
                        assertEquals(relay.copy(relayStop = RelayStop.CLEANUP), store.load())
                        deletions++
                        attempt == 4
                    },
                )
            }
            if (attempt == 2) assertTrue(result.exceptionOrNull() is java.io.IOException)
            else assertEquals(attempt == 4, result.getOrThrow())
            for (file in LocalFile.entries) {
                if (attempt < 3) assertArrayEquals(history, files.read(file)) else assertNull(files.read(file))
            }
            assertEquals(minOf(attempt, 3), leaves)
            assertEquals(maxOf(0, attempt - 2), deletions)
        }
        assertNull(store.load())
        assertEquals(folder, SyncStopping.load(directory.root)?.pending)
    }

    @Test
    fun failedStopWriteDoesNotContactRelayOrDeleteKeys() = runBlocking {
        val store = SyncPairingStore(directory.newFile())
        val relay = SyncPairing.relay("phone", "Phone")
        assertFalse(store.stopRelay(relay, { error("saved") }, { error("leave") }, { error("files") }, { error("delete") }))
    }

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
        assertNull(SyncPairing.fromJson(relay.toJson().put("relayStop", "unknown")))
        assertNull(SyncPairing.fromJson(folder.toJson().put("relayStop", "CLEANUP")))
    }
}
