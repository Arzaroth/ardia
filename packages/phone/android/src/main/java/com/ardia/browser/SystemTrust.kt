package com.ardia.browser

import java.net.HttpURLConnection
import java.net.URL
import java.security.KeyStore
import javax.net.ssl.HttpsURLConnection
import javax.net.ssl.SSLContext
import javax.net.ssl.SSLSocketFactory
import javax.net.ssl.TrustManagerFactory
import javax.net.ssl.X509TrustManager
import okhttp3.OkHttpClient

class SystemTrust(private val authorities: () -> KeyStore?) {
    private val manager: X509TrustManager by lazy {
        val factory = TrustManagerFactory.getInstance(TrustManagerFactory.getDefaultAlgorithm())
        factory.init(authorities())
        factory.trustManagers.filterIsInstance<X509TrustManager>().single()
    }

    private val connections: SSLSocketFactory by lazy(::sockets)

    private fun sockets(): SSLSocketFactory = SSLContext.getInstance("TLS").apply { init(null, arrayOf(manager), null) }.socketFactory

    fun client(): OkHttpClient.Builder = OkHttpClient.Builder().sslSocketFactory(sockets(), manager)

    fun open(url: URL): HttpURLConnection {
        val connection = url.openConnection() as? HttpURLConnection ?: throw IllegalArgumentException("only http and https addresses are allowed")
        if (connection is HttpsURLConnection) connection.sslSocketFactory = connections
        return connection
    }

    companion object {
        private const val ANDROID_AUTHORITIES = "AndroidCAStore"
        private const val SYSTEM_ALIAS = "system:"
        private val system = SystemTrust(::androidAuthorities)

        fun client(): OkHttpClient.Builder = system.client()

        fun open(url: URL): HttpURLConnection = system.open(url)

        private fun androidAuthorities(): KeyStore? {
            if (System.getProperty("java.vm.name") != "Dalvik") return null
            return systemOnly(KeyStore.getInstance(ANDROID_AUTHORITIES).apply { load(null) })
        }

        fun systemOnly(all: KeyStore): KeyStore {
            val kept = KeyStore.getInstance(KeyStore.getDefaultType()).apply { load(null) }
            for (alias in all.aliases()) if (alias.startsWith(SYSTEM_ALIAS)) kept.setCertificateEntry(alias, all.getCertificate(alias) ?: continue)
            check(kept.size() > 0) { "Android listed no system certificate authorities" }
            return kept
        }
    }
}
