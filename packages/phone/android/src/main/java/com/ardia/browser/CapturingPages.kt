package com.ardia.browser

import java.util.concurrent.ConcurrentHashMap

class CapturingPages {
    private val pages: MutableSet<String> = ConcurrentHashMap.newKeySet()

    val ids: Set<String> get() = pages.toSet()

    internal fun granted(pageId: String) {
        pages += pageId
    }

    internal fun ended(pageId: String) {
        pages -= pageId
    }
}
