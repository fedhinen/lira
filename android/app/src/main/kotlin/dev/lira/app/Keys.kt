package dev.lira.app

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import java.security.GeneralSecurityException
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/** Claves de API cifradas (AES-GCM) con una clave que no sale del Android Keystore. */
object Keys {
    private const val ALIAS = "lira-api-keys"
    private const val IV = 12

    private fun prefs(c: Context) = c.getSharedPreferences("keys", Context.MODE_PRIVATE)

    private fun secret(): SecretKey {
        val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (store.getKey(ALIAS, null) as? SecretKey)?.let { return it }
        val purposes = KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT
        val spec = KeyGenParameterSpec.Builder(ALIAS, purposes)
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .build()
        return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore").run {
            init(spec)
            generateKey()
        }
    }

    private fun cipher() = Cipher.getInstance("AES/GCM/NoPadding")

    fun set(c: Context, provider: String, key: String) {
        val cipher = cipher().apply { init(Cipher.ENCRYPT_MODE, secret()) }
        val bytes = cipher.iv + cipher.doFinal(key.trim().toByteArray())
        prefs(c).edit().putString(provider, Base64.encodeToString(bytes, Base64.NO_WRAP)).apply()
    }

    fun has(c: Context, provider: String) = prefs(c).contains(provider)

    /** Vacía si no hay clave o ya no se puede descifrar: hay que volver a pegarla. */
    fun get(c: Context, provider: String): String {
        val bytes = Base64.decode(prefs(c).getString(provider, null) ?: return "", Base64.NO_WRAP)
        return try {
            val cipher = cipher()
            cipher.init(Cipher.DECRYPT_MODE, secret(), GCMParameterSpec(128, bytes, 0, IV))
            String(cipher.doFinal(bytes, IV, bytes.size - IV))
        } catch (_: GeneralSecurityException) {
            prefs(c).edit().remove(provider).apply()
            ""
        }
    }
}
