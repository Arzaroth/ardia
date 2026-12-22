package com.ardia.android.sync

import android.app.Activity
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.util.Log
import com.ardia.android.core.CoreStore
import com.ardia.android.core.ExpoDatabase
import com.ardia.android.telemetry.Counted
import com.ardia.android.telemetry.NativeTelemetry
import com.ardia.mobile.CachedSyncView
import com.ardia.mobile.ChainStatus
import com.ardia.mobile.CoreEvent
import com.ardia.mobile.CoreException
import com.ardia.mobile.FolderCheck
import com.ardia.mobile.HistoryRemoval
import com.ardia.mobile.HistoryScope
import com.ardia.mobile.LocalFile
import com.ardia.mobile.LocalStore
import com.ardia.mobile.OpenRequest
import com.ardia.mobile.PhraseCheck
import com.ardia.mobile.Received
import com.ardia.mobile.ReceivedTab
import com.ardia.mobile.SyncAttention
import com.ardia.mobile.SyncCode
import com.ardia.mobile.SyncCycle
import com.ardia.mobile.SyncSession
import com.ardia.mobile.SyncStart
import com.ardia.mobile.SyncView
import com.ardia.mobile.TabAction
import com.ardia.mobile.TabOrigin
import com.ardia.mobile.UrlKind
import com.ardia.mobile.UrlSource
import com.ardia.mobile.cleanTitle
import com.ardia.mobile.kit.asFlow
import com.ardia.mobile.phraseCheck
import com.ardia.mobile.syncCheckFolder
import com.ardia.mobile.syncEntropyOf
import com.ardia.mobile.syncNewDeviceId
import com.ardia.mobile.syncPrepareFresh
import com.ardia.mobile.syncStoreAt
import com.ardia.mobile.validateExternalUrl
import com.ardia.sync.DriveAccessRequired
import com.ardia.sync.SyncController
import com.ardia.sync.core.SyncKeys
import com.ardia.sync.core.SyncStorageUnavailable
import com.google.android.gms.auth.api.identity.AuthorizationResult
import java.io.File
import java.util.Arrays
import java.util.UUID
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

sealed interface SyncHealth {
    data object Off : SyncHealth
    data object Connecting : SyncHealth
    data class Ok(val syncedAtMs: Long?) : SyncHealth
    data object Offline : SyncHealth
    data object FolderProblem : SyncHealth
    data object NeedsReset : SyncHealth
    data object ChainMissing : SyncHealth
}

data class SyncState(
    val health: SyncHealth = SyncHealth.Off,
    val pairing: SyncPairing? = null,
    val view: SyncView? = null,
    val pending: ULong = 0u,
    val cycling: Boolean = false,
    val stopping: Boolean = false,
    val connecting: Boolean = false,
    val waitingForApproval: Boolean = false,
    val phraseAdded: Boolean = false,
    val problem: String? = null,
    val legacySyncProblem: String? = null,
    val lastSyncedAtMs: Long? = null,
) {
    val isEnabled: Boolean get() = pairing != null
}

data class ReceivedTabNotice(val title: String, val url: String, val device: String, val deviceId: String, val spaceId: String?)

class AndroidSync(
    context: Context,
    private val store: CoreStore,
    private val scope: CoroutineScope,
    defaultDeviceName: String,
) {
    private val app = context.applicationContext
    private val resolver = app.contentResolver
    private val directory = File(app.noBackupFilesDir, "sync")
    private val stateDirectory = File(directory, "state")
    private val ledgerFile = File(directory, "inbox.json")
    private val pairingStore = SyncPairingStore(directory)
    private val vault = SyncKeyVault(File(directory, "keys"))
    private val relayRoots = SyncKeyVault(File(directory, "relay-roots"), "Ardia Relay Root")
    private val relaySeeds = SyncKeyVault(File(directory, "relay-seeds"), "Ardia Relay Signing Seed")
    private val drive = DriveAuthorization.forApp(app)
    private val expoMigration = ExpoSyncMigration(
        noBackup = app.noBackupFilesDir,
        directory = directory,
        stateDirectory = stateDirectory,
        keys = vault::adoptExpo,
        records = NativeSyncRecords(),
        isDriveAccount = { DriveAuthorization.isAccount(it) },
    )
    private val defaultName = SyncPairing.cleanDeviceName(defaultDeviceName).ifEmpty { "Android" }

    private val stateFlow = MutableStateFlow(SyncState())
    val state: StateFlow<SyncState> = stateFlow.asStateFlow()

    private val receivedFlow = MutableSharedFlow<List<ReceivedTabNotice>>(extraBufferCapacity = 8)
    val received: SharedFlow<List<ReceivedTabNotice>> = receivedFlow.asSharedFlow()

    @Volatile
    private var session: SyncSession? = null
    private var loginLink: AndroidLoginLink? = null
    private var loginController: SyncController? = null
    private var loginsLeaving: CompletableDeferred<Unit>? = null
    private var loginsRemoved = false
    private var folder: SyncTransport? = null
    private var localStore: LocalStore? = null
    private var relayStore: LocalStore? = null
    private var pendingEntropy: ByteArray? = null
    private var cycleJob: Job? = null
    private var cycleAgain = false
    private var lastCycleSucceeded = false
    private var starting: Job? = null
    private var retiring: Job? = null
    private var renaming: Job? = null
    private var pendingApproval: Job? = null
    private var foregroundTimer: Job? = null
    private var isForeground = false
    private var events: Job? = null
    private var fetchedDue: List<String> = emptyList()

    val deviceName: String get() = stateFlow.value.pairing?.deviceName ?: defaultName

    val offersGoogleDrive: Boolean get() = DriveAuthorization.configured

    private val loadedFlow = MutableStateFlow(false)
    val loaded: StateFlow<Boolean> = loadedFlow.asStateFlow()

    suspend fun start() {
        starting?.let { return it.join() }
        if (session != null || stateFlow.value.connecting || stateFlow.value.stopping) return
        var launched: Job? = null
        val job = scope.launch(start = kotlinx.coroutines.CoroutineStart.LAZY) {
            try {
                performStart()
            } finally {
                loadedFlow.value = true
                if (starting === launched) starting = null
            }
        }
        launched = job
        starting = job
        job.start()
        job.join()
    }

    suspend fun backgroundRefresh(deadlineMs: UInt): Boolean {
        if (session == null) start()
        if (session == null) return false
        return cycleNow(deadlineMs)
    }

    fun foregrounded() {
        isForeground = true
        session?.watchChanges()
        scope.launch {
            if (session == null) start()
            cycleNow()
        }
        foregroundTimer?.cancel()
        foregroundTimer = scope.launch {
            while (isActive) {
                delay(FOREGROUND_INTERVAL_MS)
                refresh()
            }
        }
    }

    suspend fun refresh() {
        if (session == null && stateFlow.value.health == SyncHealth.Offline) start() else cycleNow()
    }

    fun backgrounded() {
        isForeground = false
        session?.stopWatching()
        foregroundTimer?.cancel()
        foregroundTimer = null
        scope.launch {
            if (session != null) cycleNow()
            SyncJobs.update(app, wanted = io { wantsBackground() }, flush = stateFlow.value.pending > 0u)
        }
    }

    fun cancelCycle() {
        session?.cancel()
        folder?.cancelAll()
        cycleJob?.cancel()
    }

    fun checkPhrase(text: String): PhraseCheck = phraseCheck(words(text))

    fun usePhrase(text: String): Boolean {
        if (stateFlow.value.connecting || stateFlow.value.isEnabled) return false
        val trimmed = text.take(MOST_PHRASE_CHARS)
        if (!checkPhrase(trimmed).isValid) return false
        val entropy = try {
            syncEntropyOf(words(trimmed).joinToString(" "))
        } catch (error: CoreException) {
            return false
        }
        pendingEntropy?.let { Arrays.fill(it, 0) }
        pendingEntropy = entropy
        stateFlow.update { it.copy(phraseAdded = true, problem = null) }
        return true
    }

    fun forgetPhrase() {
        pendingEntropy?.let { Arrays.fill(it, 0) }
        pendingEntropy = null
        stateFlow.update { it.copy(phraseAdded = false, problem = null) }
    }

    fun joinRelay(input: String) {
        val code = SyncLocation.Relay.code(input) ?: return
        val state = stateFlow.value
        if (!loaded.value || state.isEnabled || state.connecting || state.stopping || state.phraseAdded) return
        stateFlow.update { it.copy(connecting = true, problem = null) }
        scope.launch {
            try {
                starting?.join()
                if (stateFlow.value.isEnabled) return@launch
                previousAppRefusal()?.let {
                    fail(it)
                    return@launch
                }
                val localState = stateStore(relay = true)
                if (localState == null) {
                    fail(RELAY_SAVE_FAILED)
                    return@launch
                }
                pendingApproval = coroutineContext[Job]
                stateFlow.update { it.copy(waitingForApproval = true) }
                val enrollment = store.core.joinSyncRelay(SyncLocation.Relay.ORIGIN, code, deviceName)
                try {
                    pendingApproval = null
                    stateFlow.update { it.copy(waitingForApproval = false) }
                    if (!isActive) return@launch
                    val pairing = SyncPairing.relay(enrollment.deviceId, deviceName)
                    if (!io { saveRelay(pairing, enrollment.root, enrollment.signingSeed, localState) }) {
                        fail(RELAY_SAVE_FAILED)
                        return@launch
                    }
                    stateFlow.update { it.copy(pairing = pairing, health = SyncHealth.Connecting) }
                    SyncJobs.update(app, wanted = true, flush = false)
                    begin(pairing, enrollment.root, enrollment.signingSeed)
                } finally {
                    enrollment.root.fill(0)
                    enrollment.signingSeed.fill(0)
                }
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (error: CoreException.Sync) {
                fail(when (error.code) {
                    SyncCode.REFUSED -> "This code is invalid or expired. Get a new code on your computer."
                    SyncCode.FOLDER_TIMED_OUT -> "Pairing timed out. Get a new code and approve this phone on your computer."
                    else -> RELAY_PAIR_FAILED
                })
            } catch (error: Exception) {
                fail(RELAY_PAIR_FAILED)
            } finally {
                pendingApproval = null
                stateFlow.update { it.copy(connecting = false, waitingForApproval = false) }
            }
        }
    }

    fun cancelPairing() {
        pendingApproval?.cancel()
    }

    private fun saveRelay(pairing: SyncPairing, root: ByteArray, seed: ByteArray, localState: LocalStore): Boolean {
        val id = pairing.deviceId
        var saved = false
        try {
            if (!relayRoots.write(id, root) || !relaySeeds.write(id, seed)) return false
            syncPrepareFresh(localState, id, emptyList())
            saved = pairingStore.save(pairing)
            return saved
        } catch (error: CoreException) {
            return false
        } finally {
            if (!saved) {
                relaySeeds.delete(id)
                relayRoots.delete(id)
            }
        }
    }

    suspend fun useFolder(treeUri: Uri): Boolean {
        if (stateFlow.value.connecting || stateFlow.value.stopping || stateFlow.value.pairing?.usesRelay == true) return false
        stateFlow.update { it.copy(connecting = true, problem = null) }
        try {
            if (stateFlow.value.pairing == null) previousAppRefusal()?.let { return fail(it) }
            val tree = treeUri.toString()
            val kept = io {
                try {
                    resolver.takePersistableUriPermission(treeUri, READ_AND_WRITE)
                    true
                } catch (error: SecurityException) {
                    false
                }
            }
            if (!kept) return fail("Ardia can’t keep access to this folder. Choose another.")
            val place = io { DocumentSyncFolder.locate(resolver, tree) }
            if (place == null) {
                releaseUnless(tree)
                return fail("Ardia can’t read this folder. Choose another.")
            }
            return connect(SyncLocation.Folder(place))
        } finally {
            stateFlow.update { it.copy(connecting = false) }
        }
    }

    suspend fun beginGoogleDrive(activity: Activity): PendingIntent? {
        if (stateFlow.value.connecting || stateFlow.value.stopping || stateFlow.value.pairing?.usesRelay == true) return null
        if (!DriveAuthorization.configured) {
            fail(DRIVE_NOT_BUILT)
            return null
        }
        if (stateFlow.value.pairing == null && pendingEntropy == null) {
            fail("Add your recovery phrase first.")
            return null
        }
        if (stateFlow.value.pairing == null) previousAppRefusal()?.let {
            fail(it)
            return null
        }
        stateFlow.update { it.copy(connecting = true, problem = null) }
        return when (val step = drive.begin(activity)) {
            is DriveSignIn.Resolve -> step.intent
            is DriveSignIn.Ready -> {
                useDrive(step.result)
                null
            }
            DriveSignIn.Failed -> {
                stateFlow.update { it.copy(connecting = false) }
                fail("Google Drive sign-in couldn’t open. Try again.")
                null
            }
        }
    }

    suspend fun finishGoogleDrive(activity: Activity, data: Intent?): Boolean {
        if (!stateFlow.value.connecting || stateFlow.value.stopping || stateFlow.value.pairing?.usesRelay == true) return false
        if (stateFlow.value.pairing == null && !stateFlow.value.phraseAdded) return false
        val result = data?.let { drive.finish(activity, it) }
        if (result == null) {
            googleDriveCancelled()
            return false
        }
        return useDrive(result)
    }

    fun googleDriveCancelled() {
        if (stateFlow.value.phraseAdded || stateFlow.value.pairing?.usesRelay == false) stateFlow.update { it.copy(connecting = false) }
    }

    private suspend fun useDrive(result: AuthorizationResult): Boolean {
        stateFlow.update { it.copy(connecting = true, problem = null) }
        try {
            val expected = stateFlow.value.pairing?.driveAccount
            val account = try {
                io { drive.verify(result, expected) }
            } catch (error: DriveAccessRequired) {
                return fail(DRIVE_WRONG_ACCOUNT)
            } catch (error: SyncStorageUnavailable) {
                return fail(DRIVE_UNREACHABLE)
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (error: Exception) {
                return fail("Google Drive sign-in couldn’t finish. Try again.")
            }
            return connect(SyncLocation.Drive(account))
        } finally {
            stateFlow.update { it.copy(connecting = false) }
        }
    }

    private suspend fun connect(location: SyncLocation.External): Boolean {
        val pairing = stateFlow.value.pairing
        if (pairing?.usesRelay == true || stateFlow.value.stopping) {
            discard(location)
            return false
        }
        val current = session
        if (pairing != null) {
            when (val key = io { vault.read(pairing.deviceId) }) {
                is SyncKeyRead.Found -> return reconnect(location, pairing, key.entropy, restarting = current != null)
                SyncKeyRead.Unavailable -> {
                    discard(location)
                    return fail("The sync key is temporarily unavailable. Try again.")
                }
                SyncKeyRead.Missing, SyncKeyRead.Damaged -> {
                    discard(location)
                    showHealth(SyncHealth.NeedsReset)
                    return fail("Ardia lost this phone’s sync key. Stop syncing, then connect again with your recovery phrase.")
                }
            }
        }
        val entropy = pendingEntropy
        if (entropy == null) {
            discard(location)
            return fail("Add your recovery phrase first.")
        }
        return pair(location, entropy)
    }

    fun setDeviceName(name: String) {
        val clean = SyncPairing.cleanDeviceName(name)
        val pairing = stateFlow.value.pairing ?: return
        if (clean.isEmpty() || clean == pairing.deviceName || pairing.relayStop != null || stateFlow.value.stopping || renaming?.isActive == true) return
        val updated = pairing.copy(deviceName = clean)
        renaming = scope.launch {
            if (io { pairingStore.save(updated) }) {
                stateFlow.update { it.copy(pairing = updated) }
                cycleNow()
            } else {
                fail("Ardia couldn’t save the new name. Try again.")
            }
        }
    }

    val canSend: Boolean get() = session != null && !stateFlow.value.stopping

    suspend fun send(url: String, title: String, toDeviceId: String, profileSyncId: String, key: String = UUID.randomUUID().toString().lowercase()): Boolean {
        if (!canSend) return false
        val current = session ?: return false
        return try {
            current.send(url, title, toDeviceId, profileSyncId, key)
            scope.launch { cycleNow() }
            true
        } catch (error: CoreException) {
            Log.w(TAG, "sync.send ${describe(error)}")
            false
        }
    }

    suspend fun cycleNow(deadlineMs: UInt? = null): Boolean {
        if (session == null || stateFlow.value.stopping) return false
        cycleJob?.let { running ->
            cycleAgain = true
            running.join()
            return lastCycleSucceeded
        }
        val job = scope.launch {
            do {
                cycleAgain = false
                runCycle(deadlineMs)
            } while (cycleAgain && isActive)
        }
        cycleJob = job
        job.invokeOnCompletion { if (cycleJob === job) cycleJob = null }
        job.join()
        return lastCycleSucceeded
    }

    fun stop(forgetRelayLocally: Boolean = false) {
        val state = stateFlow.value
        if (state.pairing == null || state.stopping || state.connecting || state.health == SyncHealth.Connecting) return
        stateFlow.update { it.copy(stopping = true) }
        scope.launch {
            try {
                cancelCycle()
                cycleJob?.join()
                renaming?.join()
                starting?.join()
                stateFlow.value.pairing?.let {
                    if (!forgetRelayLocally || (it == state.pairing && it.relayStop == RelayStop.PENDING)) {
                        finishStop(it, forgetRelayLocally)
                    }
                }
            } finally {
                stateFlow.update { it.copy(stopping = false) }
            }
        }
    }

    private suspend fun finishStop(pairing: SyncPairing, forgetRelayLocally: Boolean = false) {
        if (pairing.usesRelay) {
            if (!stopRelay(pairing, forgetRelayLocally)) {
                stateFlow.update { it.copy(health = SyncHealth.Offline) }
                return
            }
            disconnectLogins()
        } else {
            disconnectLogins()
            val current = session
            var landed = false
            if (current != null) {
                folder?.resume()
                val local = io { LocalBrowsingBuilder.build(store, deviceName, emptyList()) }
                landed = try {
                    current.stop(local)
                } catch (error: CoreException) {
                    Log.w(TAG, "sync.stop ${describe(error)}")
                    false
                }
                if (!landed) runCatching { current.retire() }
            }
            io {
                val pendingKept = !landed && !pairing.usesDrive && SyncStopping.record(pairing, directory)
                if (!pendingKept) vault.delete(pairing.deviceId)
                if (landed) SyncStopping.ghost(pairing.ghosts, directory)
                pairingStore.remove()
                if (!pendingKept) release(pairing.treeUri)
                pairing.driveAccount?.let(drive::disconnect)
            }
        }
        closeSession()
        fetchedDue = emptyList()
        stateFlow.value = SyncState(phraseAdded = pendingEntropy != null)
        SyncJobs.update(app, wanted = io { wantsBackground() }, flush = false)
    }

    private suspend fun stopRelay(pairing: SyncPairing, forgetLocally: Boolean): Boolean {
        return try {
            pairingStore.stopRelay(
                pairing,
                saved = { saved -> stateFlow.update { it.copy(pairing = saved) } },
                leave = {
                    suspendLogins()
                    if (session == null) openSession(pairing)
                    session?.stop(LocalBrowsingBuilder.bare(pairing.deviceName)) == true
                },
                files = { stateStore(relay = true) },
                deleteKeys = { relaySeeds.delete(pairing.deviceId) && relayRoots.delete(pairing.deviceId) },
                forgetLocally = forgetLocally,
            )
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (error: Exception) {
            Log.w(TAG, "sync.stop ${error.javaClass.simpleName}")
            false
        } finally {
            if (stateFlow.value.pairing?.relayStop != null) closeSession()
        }
    }

    private suspend fun performStart() {
        listen()
        val loaded = io { loadPairing() }
        val previousApp = io { previousApp() }
        val pairing = loaded ?: when (val outcome = io { expoMigration.run(previousApp, expoBrowsing(), defaultName) }) {
            is ExpoSyncOutcome.Migrated -> {
                NativeTelemetry.count(Counted.LegacySyncMigrated)
                outcome.pairing
            }
            else -> {
                showUnpaired(previousApp, outcome)
                return
            }
        }
        if (loaded != null) {
            io { expoMigration.guard(pairing, previousApp) }?.let { problem ->
                NativeTelemetry.count(Counted.LegacySyncHeld)
                stateFlow.update { it.copy(pairing = null, health = SyncHealth.Off, legacySyncProblem = problem) }
                return
            }
        }
        stateFlow.update { it.copy(pairing = pairing, health = SyncHealth.Connecting, legacySyncProblem = null) }
        SyncJobs.update(app, wanted = true, flush = false)
        if (pairing.relayStop != null) {
            if (stateFlow.value.stopping) return
            stateFlow.update { it.copy(stopping = true) }
            try {
                finishStop(pairing)
            } finally {
                stateFlow.update { it.copy(stopping = false) }
            }
            return
        }
        openSession(pairing)
    }

    private suspend fun openSession(pairing: SyncPairing) {
        val location = pairing.location
        if (location == SyncLocation.Relay && pairing.folderIdentity != location.identity) {
            showHealth(SyncHealth.NeedsReset)
            return
        }
        val roots = if (pairing.usesRelay) relayRoots else vault
        when (val key = io { roots.read(pairing.deviceId) }) {
            is SyncKeyRead.Found -> {
                if (location is SyncLocation.External && !io { hasAccessTo(location) }) {
                    Arrays.fill(key.entropy, 0)
                    val problem = when {
                        !pairing.usesDrive -> "Ardia lost access to the sync folder. Choose it again."
                        DriveAuthorization.configured -> DRIVE_RECONNECT
                        else -> DRIVE_NOT_BUILT
                    }
                    stateFlow.update { it.copy(health = SyncHealth.FolderProblem, problem = problem) }
                    return
                }
                if (pairing.usesRelay) {
                    try {
                        when (val seed = io { relaySeeds.read(pairing.deviceId) }) {
                            is SyncKeyRead.Found -> begin(pairing, key.entropy, seed.entropy)
                            SyncKeyRead.Unavailable -> showHealth(SyncHealth.Offline)
                            SyncKeyRead.Missing, SyncKeyRead.Damaged -> showHealth(SyncHealth.NeedsReset)
                        }
                    } finally {
                        key.entropy.fill(0)
                    }
                } else {
                    begin(pairing, key.entropy)
                }
            }
            SyncKeyRead.Unavailable -> stateFlow.update { it.copy(health = SyncHealth.Offline) }
            SyncKeyRead.Missing, SyncKeyRead.Damaged -> showHealth(SyncHealth.NeedsReset)
        }
    }

    private suspend fun showUnpaired(previousApp: LegacyExpoSync, outcome: ExpoSyncOutcome) {
        val held = (outcome as? ExpoSyncOutcome.Held)?.problem
        when (outcome) {
            is ExpoSyncOutcome.Held -> NativeTelemetry.count(Counted.LegacySyncHeld)
            is ExpoSyncOutcome.Lost -> NativeTelemetry.count(Counted.LegacySyncLost)
            is ExpoSyncOutcome.Retiring -> NativeTelemetry.count(Counted.LegacySyncRetiring)
            else -> Unit
        }
        stateFlow.update {
            it.copy(
                health = SyncHealth.Off,
                pairing = null,
                legacySyncProblem = held,
                problem = (outcome as? ExpoSyncOutcome.Lost)?.problem ?: it.problem,
            )
        }
        if (previousApp == LegacyExpoSync.Absent && io { !pairingStore.file.exists() }) disconnectLogins()
        if (held == null) retirePending()
        SyncJobs.update(app, wanted = io { wantsBackground() }, flush = false)
    }

    private fun expoBrowsing(): ExpoBrowsingImport = when (store.expoUpgrade.database) {
        is ExpoDatabase.Imported, ExpoDatabase.AlreadyImported -> ExpoBrowsingImport.READY
        ExpoDatabase.OlderAppPending -> ExpoBrowsingImport.PENDING
        ExpoDatabase.Unreadable -> ExpoBrowsingImport.FAILED
        ExpoDatabase.NoExpoData -> ExpoBrowsingImport.MISSING
    }

    private inner class NativeSyncRecords : ExpoSyncRecords {
        override fun hasPairing(): Boolean = pairingStore.file.exists()

        override fun savePairing(pairing: SyncPairing): Boolean = pairingStore.save(pairing)

        override fun stoppingDeviceId(): String? = SyncStopping.load(directory)?.pending?.deviceId

        override fun recordStopping(pairing: SyncPairing): Boolean = SyncStopping.record(pairing, directory)

        override fun ghost(deviceIds: List<String>): Boolean = SyncStopping.ghost(deviceIds, directory)
    }

    private fun loadPairing(): SyncPairing? {
        val pairing = pairingStore.load() ?: return null
        if (pairing.usesRelay) return pairing
        if (SyncStopping.load(directory)?.pending?.deviceId == pairing.deviceId) {
            pairingStore.remove()
            return null
        }
        return pairing
    }

    private fun listen() {
        if (events != null) return
        events = scope.launch {
            store.core.events().asFlow().collect { event ->
                if (stateFlow.value.stopping || stateFlow.value.pairing?.relayStop != null) return@collect
                when (event) {
                    is CoreEvent.SyncNeedsAttention -> when (event.reason) {
                        SyncAttention.STATE_UNREADABLE -> showHealth(SyncHealth.NeedsReset)
                        SyncAttention.CHAIN_MISSING -> stateFlow.update { it.copy(health = SyncHealth.ChainMissing) }
                    }
                    is CoreEvent.SyncStatusChanged -> stateFlow.update { current ->
                        val health = if (event.status == ChainStatus.UNAVAILABLE && current.health is SyncHealth.Ok) SyncHealth.Offline else current.health
                        current.copy(pending = event.pending, health = health)
                    }
                    is CoreEvent.SyncChangesWaiting -> if (isForeground) launch { cycleNow() }
                    else -> Unit
                }
            }
        }
    }

    private suspend fun stateStore(relay: Boolean = false): LocalStore? {
        (if (relay) relayStore else localStore)?.let { return it }
        val target = if (relay) File(directory, "relay-state") else stateDirectory
        return io {
            target.mkdirs()
            try {
                syncStoreAt(target.absolutePath)
            } catch (error: CoreException) {
                Log.w(TAG, "sync.store ${describe(error)}")
                null
            }
        }?.also { if (relay) relayStore = it else localStore = it }
    }

    private suspend fun begin(pairing: SyncPairing, entropy: ByteArray, signingSeed: ByteArray? = null) {
        var opened: SyncTransport? = null
        var began: SyncSession? = null
        var cachedView: SyncView? = null
        try {
            val localState = stateStore(pairing.usesRelay)
            if (localState == null) {
                stateFlow.update { it.copy(health = SyncHealth.Offline) }
                return
            }
            val start = SyncStart(pairing.deviceId, entropy, pairing.folderIdentity, pairing.chainSeen)
            val started = when (val location = pairing.location) {
                SyncLocation.Relay -> store.core.startRelaySync(start, SyncLocation.Relay.ORIGIN, requireNotNull(signingSeed), localState)
                is SyncLocation.External -> {
                    opened = transport(location, keysFor(location, entropy))
                    store.core.startSync(start, opened, localState)
                }
            }
            closeSession()
            began = started.session
            session = started.session
            if (isForeground) started.session.watchChanges()
            folder = opened
            if (stateFlow.value.stopping) return
            val cached = started.cached
            cachedView = (cached as? CachedSyncView.Read)?.snapshot?.view
            if (cached is CachedSyncView.Read) showView(cached.snapshot.view, cached.snapshot.syncedAtMs)
            stateFlow.update { it.copy(health = SyncHealth.Ok(it.lastSyncedAtMs)) }
        } catch (error: CoreException) {
            Log.w(TAG, "sync.start ${describe(error)}")
            showHealth(healthFor(error, opened) ?: SyncHealth.Offline)
            return
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (error: Exception) {
            Log.e(TAG, "sync.start unexpected ${error.javaClass.simpleName}")
            stateFlow.update { it.copy(health = SyncHealth.Offline) }
            return
        } finally {
            Arrays.fill(entropy, 0)
            signingSeed?.fill(0)
        }
        began?.let { connectLogins(pairing, it, cachedView) }
        cycleNow()
    }

    private suspend fun connectLogins(pairing: SyncPairing, opened: SyncSession, cachedView: SyncView?) {
        loginsLeaving?.await()
        if (session !== opened) return
        val leaving = loginsLeaving
        val link = AndroidLoginLink(
            session = opened,
            deviceId = pairing.deviceId,
            vault = if (pairing.usesRelay) relayRoots else vault,
            store = store,
            isCurrent = { it === session },
            cycleCurrent = { bound -> scope.launch { if (session === bound) cycleNow() }.join() },
        )
        val controller = try {
            io { SyncController.connected(app, pairing.deviceId, link) }
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (error: Exception) {
            Log.w(TAG, "sync.logins.connect ${error.javaClass.simpleName}")
            return
        }
        if (session !== opened || loginsLeaving !== leaving) {
            SyncController.suspended(controller)
            return
        }
        suspendLogins()
        loginLink = link
        loginController = controller
        loginsRemoved = false
        cachedView?.let { link.show(controller, it, fresh = false) }
    }

    private fun mirrorLogins(current: SyncSession, cycle: SyncCycle) {
        val link = loginLink ?: return
        val controller = loginController ?: return
        if (link.session !== current || session !== current) return
        val snapshot = cycle.snapshot
        when {
            snapshot != null -> link.show(controller, snapshot.view, fresh = cycle.status == ChainStatus.OK)
            cycle.status == ChainStatus.OK -> link.confirm(controller)
        }
    }

    private fun suspendLogins() {
        val controller = loginController
        loginLink?.forget()
        loginLink = null
        loginController = null
        controller?.let { SyncController.suspended(it) }
    }

    private fun disconnectLogins() {
        loginLink?.forget()
        loginLink = null
        loginController = null
        if (loginsRemoved) return
        loginsRemoved = true
        val left = CompletableDeferred<Unit>()
        loginsLeaving = left
        SyncController.disconnected(app) { removed ->
            left.complete(Unit)
            if (!removed) scope.launch { loginsRemoved = false }
        }
    }

    private fun showHealth(health: SyncHealth) {
        stateFlow.update { it.copy(health = health) }
        if (health == SyncHealth.NeedsReset && !stateFlow.value.stopping) disconnectLogins()
    }

    private suspend fun runCycle(deadlineMs: UInt?) {
        lastCycleSucceeded = false
        val current = session ?: return
        val currentFolder = folder
        currentFolder?.resume()
        stateFlow.update { it.copy(cycling = true) }
        try {
            val local = io { LocalBrowsingBuilder.build(store, deviceName, fetchedDue) }
            val cycle = current.cycle(local, false, deadlineMs)
            if (session !== current) return
            fetchedDue = cycle.visitsDue
            stateFlow.update { it.copy(pending = cycle.pending) }
            val pairing = stateFlow.value.pairing
            if (cycle.chainSeen && pairing != null && !pairing.chainSeen) {
                val updated = pairing.copy(chainSeen = true)
                if (io { pairingStore.save(updated) }) stateFlow.update { it.copy(pairing = updated) }
            }
            cycle.snapshot?.let { showView(it.view, it.syncedAtMs) }
            when (cycle.status) {
                ChainStatus.OK -> {
                    val now = System.currentTimeMillis()
                    stateFlow.update { it.copy(lastSyncedAtMs = now, health = SyncHealth.Ok(now)) }
                    lastCycleSucceeded = true
                }
                ChainStatus.MISSING -> stateFlow.update { it.copy(health = SyncHealth.ChainMissing) }
                ChainStatus.UNAVAILABLE -> stateFlow.update { it.copy(health = SyncHealth.Offline) }
            }
            mirrorLogins(current, cycle)
            val notices = openReceived(cycle.received, current)
            removeHistory(cycle.historyRemoved, current)
            if (notices.isNotEmpty()) receivedFlow.tryEmit(notices)
        } catch (error: CoreException) {
            Log.w(TAG, "sync.cycle ${describe(error)}")
            if (session === current) healthFor(error, currentFolder)?.let(::showHealth)
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (error: Exception) {
            Log.e(TAG, "sync.cycle unexpected ${error.javaClass.simpleName}")
            stateFlow.update { it.copy(health = SyncHealth.Offline) }
        } finally {
            stateFlow.update { it.copy(cycling = false) }
        }
    }

    private suspend fun openReceived(received: List<ReceivedTab>, current: SyncSession): List<ReceivedTabNotice> {
        if (received.isEmpty()) return emptyList()
        val ledger = io { SyncInboxLedger.load(ledgerFile) }
        val held = store.currentTabsSnapshot().open.mapNotNullTo(HashSet()) { it.receivedKey }
        val handled = ArrayList<ReceivedTab>()
        val opened = ArrayList<String>()
        val notices = ArrayList<ReceivedTabNotice>()
        for (tab in received.take(MOST_RECEIVED)) {
            if (SyncInboxLedger.tab(tab.key) in ledger) {
                handled += tab
                continue
            }
            if (tab.key in held) {
                opened += SyncInboxLedger.tab(tab.key)
                handled += tab
                continue
            }
            when (val outcome = openTab(tab)) {
                ReceivedOpen.Refused -> handled += tab
                ReceivedOpen.Failed -> Unit
                is ReceivedOpen.Opened -> {
                    held += tab.key
                    handled += tab
                    opened += SyncInboxLedger.tab(tab.key)
                    notices += outcome.notice
                }
            }
        }
        if (opened.isNotEmpty()) {
            try {
                store.core.checkpoint()
            } catch (error: CoreException) {
                Log.w(TAG, "sync.received.commit ${describe(error)}")
                return notices
            }
            ledger.remember(opened)
            if (!io { ledger.save() }) {
                Log.w(TAG, "sync.received.ledger")
                return notices
            }
        }
        if (handled.isNotEmpty()) {
            try {
                current.acknowledge(handled)
            } catch (error: CoreException) {
                Log.w(TAG, "sync.received.ack ${describe(error)}")
            }
        }
        return notices
    }

    private sealed interface ReceivedOpen {
        data class Opened(val notice: ReceivedTabNotice) : ReceivedOpen
        data object Refused : ReceivedOpen
        data object Failed : ReceivedOpen
    }

    private fun openTab(tab: ReceivedTab): ReceivedOpen {
        val validated = try {
            validateExternalUrl(tab.url, UrlSource.SYNC)
        } catch (error: CoreException) {
            return ReceivedOpen.Refused
        }
        if (validated.kind != UrlKind.Web) return ReceivedOpen.Refused
        val title = cleanTitle(tab.title)
        val spaceId = tab.profileSyncId.ifEmpty { null }
        val request = OpenRequest(
            url = validated.url,
            title = title,
            origin = TabOrigin.SENT,
            isPrivate = false,
            after = null,
            selecting = false,
            spaceId = spaceId,
            received = Received(tab.key, tab.fromDevice.ifEmpty { null }),
            pinnedKey = null,
        )
        val result = store.apply(TabAction.Open(request)) ?: return ReceivedOpen.Failed
        if (result.opened == null) return ReceivedOpen.Refused
        return ReceivedOpen.Opened(ReceivedTabNotice(title, validated.url, tab.fromDevice, tab.fromDeviceId, spaceId))
    }

    private suspend fun removeHistory(removals: List<HistoryRemoval>, current: SyncSession) {
        if (removals.isEmpty()) return
        val done = removals.filter { deleteHistory(it) }
        if (done.isEmpty()) return
        try {
            current.acknowledgeRemovals(done)
        } catch (error: CoreException) {
            Log.w(TAG, "sync.removals.ack ${describe(error)}")
        }
    }

    private suspend fun deleteHistory(removal: HistoryRemoval): Boolean {
        val space = removal.profileSyncId
        val where = if (space == null) HistoryScope.Everywhere else HistoryScope.Space(space)
        return try {
            store.history.deleteUrls(removal.urls, where)
            if (removal.includesUnassigned && space != null) store.history.deleteUrls(removal.urls, HistoryScope.NoSpace)
            true
        } catch (error: CoreException) {
            Log.w(TAG, "sync.removals.delete ${describe(error)}")
            false
        }
    }

    private fun showView(view: SyncView, syncedAtMs: Long?) {
        stateFlow.update { it.copy(view = view, lastSyncedAtMs = syncedAtMs ?: it.lastSyncedAtMs) }
    }

    private suspend fun pair(location: SyncLocation.External, entropy: ByteArray): Boolean {
        previousAppRefusal()?.let { problem ->
            discard(location)
            return fail(problem)
        }
        refusal(location, entropy, fresh = true)?.let { problem ->
            discard(location)
            return fail(problem)
        }
        retirePending()
        stateFlow.value.legacySyncProblem?.let { discard(location); return fail(it) }
        val previous = stateFlow.value.pairing
        val localState = stateStore() ?: return fail("Ardia couldn’t finish connecting. Try again.")
        val paired = io {
            val deviceId = try {
                syncNewDeviceId()
            } catch (error: CoreException) {
                return@io null
            }
            if (!vault.write(deviceId, entropy)) return@io null
            val stopped = SyncStopping.load(directory)?.deviceIds ?: emptyList()
            val replaced = (previous?.let { listOf(it.deviceId) + it.ghosts } ?: emptyList()) + stopped
            val ghosts = SyncPairing.uniqueIds(replaced, excluding = deviceId)
            val pairing = SyncPairing(
                deviceId = deviceId,
                deviceName = deviceName,
                treeUri = "",
                subfolder = null,
                folderName = "",
                folderIdentity = "",
                chainSeen = location is SyncLocation.Drive,
                ghosts = ghosts,
            ).at(location)
            val prepared = try {
                syncPrepareFresh(localState, deviceId, ghosts)
                true
            } catch (error: CoreException) {
                Log.w(TAG, "sync.prepare ${describe(error)}")
                false
            }
            if (!prepared || !pairingStore.save(pairing)) {
                vault.delete(deviceId)
                return@io null
            }
            for (id in stopped) if (id != deviceId) vault.delete(id)
            SyncStopping.clear(directory)
            previous?.let { leave(it, pairing) }
            pairing
        }
        if (paired == null) {
            discard(location)
            return fail("Ardia couldn’t finish connecting. Try again.")
        }
        val copy = entropy.copyOf()
        forgetPhrase()
        stateFlow.update { it.copy(pairing = paired, problem = null, health = SyncHealth.Connecting) }
        SyncJobs.update(app, wanted = true, flush = false)
        begin(paired, copy)
        return true
    }

    private suspend fun reconnect(location: SyncLocation.External, pairing: SyncPairing, entropy: ByteArray, restarting: Boolean = false): Boolean {
        refusal(location, entropy, fresh = false)?.let { problem ->
            Arrays.fill(entropy, 0)
            discard(location)
            return fail(problem)
        }
        val updated = moved(pairing, location)
        if (!io { pairingStore.save(updated) }) {
            Arrays.fill(entropy, 0)
            discard(location)
            return fail("Ardia couldn’t save the folder. Try again.")
        }
        if (restarting) {
            cancelCycle()
            cycleJob?.join()
            closeSession()
        }
        io { leave(pairing, updated) }
        stateFlow.update { it.copy(pairing = updated, problem = null, health = SyncHealth.Connecting) }
        begin(updated, entropy)
        return true
    }

    private suspend fun retirePending() {
        retiring?.let { return it.join() }
        if (stateFlow.value.pairing != null) return
        val stopped = io { SyncStopping.load(directory)?.pending } ?: return
        io { expoMigration.guard(stopped, previousApp(), retiring = true) }?.let { problem ->
            stateFlow.update { it.copy(legacySyncProblem = problem) }
            return
        }
        val job = scope.launch { retire(stopped) }
        retiring = job
        job.join()
        retiring = null
    }

    private suspend fun retire(stopped: SyncPairing) {
        val location = stopped.location as? SyncLocation.External ?: return
        val key = io { vault.read(stopped.deviceId) }
        if (key !is SyncKeyRead.Found) {
            if (key == SyncKeyRead.Missing || key == SyncKeyRead.Damaged) io { SyncStopping.landed(stopped.deviceId, directory) }
            return
        }
        if (!io { hasAccessTo(location) }) {
            Arrays.fill(key.entropy, 0)
            return
        }
        val localState = stateStore()
        if (localState == null) {
            Arrays.fill(key.entropy, 0)
            return
        }
        io { runCatching { localState.remove(LocalFile.SNAPSHOT) } }
        val started = try {
            store.core.startSync(
                SyncStart(stopped.deviceId, key.entropy, stopped.folderIdentity, stopped.chainSeen),
                transport(location, keysFor(location, key.entropy)),
                localState,
            )
        } catch (error: CoreException) {
            Log.w(TAG, "sync.retire.start ${describe(error)}")
            return
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (error: Exception) {
            Log.e(TAG, "sync.retire.start unexpected ${error.javaClass.simpleName}")
            return
        } finally {
            Arrays.fill(key.entropy, 0)
        }
        started.session.use { retiringSession ->
            val landed = try {
                retiringSession.stop(LocalBrowsingBuilder.bare(stopped.deviceName))
            } catch (error: CoreException) {
                Log.w(TAG, "sync.retire.stop ${describe(error)}")
                false
            }
            if (!landed) {
                runCatching { retiringSession.retire() }
                return
            }
        }
        io {
            vault.delete(stopped.deviceId)
            SyncStopping.landed(stopped.deviceId, directory)
            if (stateFlow.value.pairing?.treeUri != stopped.treeUri) release(stopped.treeUri)
        }
    }

    private fun transport(location: SyncLocation.External, keys: SyncKeys?): SyncTransport = when (location) {
        is SyncLocation.Folder -> DocumentSyncFolder(resolver, location.place)
        is SyncLocation.Drive -> DriveSyncFolder(drive.client(location.account), keys) { drive.hasAccess(location.account) }
    }

    private fun keysFor(location: SyncLocation.External, entropy: ByteArray): SyncKeys? =
        if (location is SyncLocation.Drive) SyncKeys(entropy) else null

    private fun hasAccessTo(location: SyncLocation.External): Boolean = when (location) {
        is SyncLocation.Folder -> DocumentSyncFolder.hasPersistedAccess(resolver, location.place.treeUri)
        is SyncLocation.Drive -> drive.hasAccess(location.account)
    }

    private fun moved(pairing: SyncPairing, location: SyncLocation.External): SyncPairing =
        pairing.at(location).let { if (location is SyncLocation.Drive) it.copy(chainSeen = true) else it }

    private suspend fun refusal(location: SyncLocation.External, entropy: ByteArray, fresh: Boolean): String? {
        val probe = transport(location, null)
        val check = io { syncCheckFolder(entropy, probe) }
        if (location is SyncLocation.Drive) {
            return when (check) {
                FolderCheck.MATCHES -> null
                FolderCheck.NO_SYNC_DATA -> "There’s no sync data in this Google account yet. Set up Google Drive sync on your Mac first."
                FolderCheck.MISMATCH -> "This recovery phrase doesn’t match the Google Drive sync data. Check the phrase and Google account on your Mac."
                FolderCheck.UNAVAILABLE -> if (probe.accessLost) DRIVE_WRONG_ACCOUNT else DRIVE_UNREACHABLE
            }
        }
        if (!fresh) return if (check == FolderCheck.MATCHES) null else "This folder doesn’t have your Mac’s sync data."
        return when (check) {
            FolderCheck.MATCHES, FolderCheck.NO_SYNC_DATA -> null
            FolderCheck.MISMATCH -> "This folder belongs to a different recovery phrase."
            FolderCheck.UNAVAILABLE -> "Ardia can’t read this folder. Make sure it’s on this phone."
        }
    }

    private suspend fun discard(location: SyncLocation.External) {
        when (location) {
            is SyncLocation.Folder -> releaseUnless(location.place.treeUri)
            is SyncLocation.Drive -> if (stateFlow.value.pairing?.driveAccount != location.account) io { drive.disconnect(location.account) }
        }
    }

    private fun leave(previous: SyncPairing, next: SyncPairing) {
        if (previous.treeUri.isNotEmpty() && previous.treeUri != next.treeUri) release(previous.treeUri)
        val account = previous.driveAccount
        if (account != null && account != next.driveAccount) drive.disconnect(account)
    }

    private fun wantsBackground(): Boolean =
        stateFlow.value.pairing != null || SyncStopping.load(directory)?.pending != null

    private fun closeSession() {
        suspendLogins()
        val closing = session
        session = null
        folder = null
        closing?.let {
            it.stopWatching()
            runCatching { it.close() }
        }
    }

    private fun healthFor(error: CoreException, current: SyncTransport?): SyncHealth? = when (error) {
        is CoreException.Cancelled -> null
        is CoreException.Sync -> when (error.code) {
            SyncCode.DAMAGED, SyncCode.STATE_UNREADABLE, SyncCode.BAD_KEYS, SyncCode.RETIRED -> SyncHealth.NeedsReset
            SyncCode.FOLDER_MISSING -> SyncHealth.FolderProblem
            SyncCode.FOLDER_UNAVAILABLE ->
                if (current != null && (current.accessLost || !current.hasAccess())) SyncHealth.FolderProblem else SyncHealth.Offline
            else -> SyncHealth.Offline
        }
        else -> SyncHealth.Offline
    }

    private fun fail(message: String): Boolean {
        stateFlow.update { it.copy(problem = message) }
        return false
    }

    private suspend fun releaseUnless(treeUri: String) {
        if (treeUri.isEmpty() || stateFlow.value.pairing?.treeUri == treeUri) return
        io { release(treeUri) }
    }

    private fun previousApp(): LegacyExpoSync = LegacyExpoSync.read(app.noBackupFilesDir)

    private suspend fun previousAppRefusal(): String? =
        stateFlow.value.legacySyncProblem ?: io { expoMigration.refusal(previousApp()) }

    private fun release(treeUri: String) {
        if (treeUri.isEmpty() || pairingStore.load()?.treeUri == treeUri) return
        if (SyncStopping.load(directory)?.pending?.treeUri == treeUri) return
        if (previousApp().holdsFolder(treeUri)) return
        try {
            resolver.releasePersistableUriPermission(Uri.parse(treeUri), READ_AND_WRITE)
        } catch (error: SecurityException) {
        }
    }

    private suspend fun <T> io(block: suspend () -> T): T = withContext(Dispatchers.IO) { block() }

    companion object {
        private const val TAG = "ArdiaSync"
        private const val RELAY_PAIR_FAILED = "Couldn’t pair this phone. Check your connection and get a new code on your computer."
        private const val RELAY_SAVE_FAILED = "Ardia couldn’t save the pairing. Unlock your phone and try again with a new code."
        private const val DRIVE_NOT_BUILT = "Google Drive isn’t available in this build."
        private const val DRIVE_RECONNECT = "Reconnect Google Drive to keep syncing."
        private const val DRIVE_WRONG_ACCOUNT = "Choose the Google account you originally used for sync."
        private const val DRIVE_UNREACHABLE = "Google Drive couldn’t be reached. Check your connection and try again."
        const val FOREGROUND_INTERVAL_MS = 60_000L
        private const val MOST_RECEIVED = 64
        private const val MOST_PHRASE_CHARS = 1024
        private const val MOST_WORDS = 64
        const val READ_AND_WRITE = Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION

        private fun words(text: String): List<String> =
            text.take(MOST_PHRASE_CHARS).split(Regex("\\s+")).filter(String::isNotEmpty).take(MOST_WORDS)

        private fun describe(error: CoreException): String = when (error) {
            is CoreException.Sync -> "sync ${error.code.name}"
            is CoreException.Storage -> "storage ${error.code.name}"
            else -> error.javaClass.simpleName
        }
    }
}
