package app.tellycine.core.m3u

import com.google.gson.JsonElement
import com.google.gson.JsonObject
import com.google.gson.JsonParser
import java.util.Base64

/** How a stream is protected, as its playlist says. */
sealed interface StreamDrm {
    /** Unlocked with [keys]: each key by its id, both 32 lower-case hex digits. */
    data class ClearKey(val keys: Map<String, String>) : StreamDrm {
        /** The keys as a ClearKey licence, the way a licence server would send them (W3C EME, 9.1.4). */
        fun licence(): String = keys.entries.joinToString(",", """{"keys":[""", """],"type":"temporary"}""") { (id, key) ->
            """{"kty":"oct","kid":"${base64Url(id)}","k":"${base64Url(key)}"}"""
        }

        // Not the keys, which don't belong in logs.
        override fun toString() = "ClearKey(${keys.size})"
    }

    /** Protected in a way Tellycine can't unlock; [name] is what it's called, for people. */
    data class Unsupported(val name: String) : StreamDrm

    /** As it's kept in the database and passed to the player, for [decode] to read back. */
    fun encode(): String = when (this) {
        is ClearKey -> CLEARKEY + "|" + keys.entries.joinToString(",") { "${it.key}:${it.value}" }
        is Unsupported -> "unsupported|$name"
    }

    companion object {
        private const val CLEARKEY = "clearkey"
        private const val PROPERTY = "inputstream.adaptive."
        private val HEX_128 = Regex("[0-9a-f]{32}")

        fun decode(text: String?): StreamDrm? {
            val value = text?.substringAfter('|', "")?.ifEmpty { null } ?: return null
            return when (text.substringBefore('|')) {
                CLEARKEY -> pairs(value).ifEmpty { null }?.let(::ClearKey)
                "unsupported" -> Unsupported(value)
                else -> null
            }
        }

        /**
         * Reads an entry's `#KODIPROP` properties (lower-case names), as Kodi's inputstream.adaptive
         * takes them: `drm` (JSON), else `drm_legacy`, else the older `license_type` and `license_key`.
         * Null when they don't say it's protected.
         */
        fun fromKodi(properties: Map<String, String>): StreamDrm? =
            properties[PROPERTY + "drm"]?.let(::fromJson)
                ?: properties[PROPERTY + "drm_legacy"]?.let { value ->
                    val parts = value.split('|')
                    from(parts[0], parts.getOrNull(1))
                }
                ?: properties[PROPERTY + "license_type"]?.let { from(it, properties[PROPERTY + "license_key"]) }

        /** `{"org.w3.clearkey":{"license":{"keyids":{"<id>":"<key>"}}}}`, with one or more systems. */
        private fun fromJson(text: String): StreamDrm? {
            val systems = json(text) as? JsonObject ?: return null
            val found = systems.entrySet().mapNotNull { (system, settings) ->
                val licence = (settings as? JsonObject)?.get("license") as? JsonObject
                val ids = licence?.get("keyids") as? JsonObject
                if (isClearKey(system) && ids != null) clearKey(keysIn(ids)) else from(system, licence?.get("server_url").text())
            }
            // One that can be unlocked, whichever is named first.
            return found.firstOrNull { it is ClearKey } ?: found.firstOrNull()
        }

        private fun from(system: String, licence: String?): StreamDrm? {
            val name = system.trim().lowercase()
            return when {
                name.isEmpty() || name == "none" -> null
                isClearKey(name) -> clearKey(keysIn(licence.orEmpty()))
                name == "com.widevine.alpha" -> Unsupported("Widevine")
                name == "com.microsoft.playready" -> Unsupported("PlayReady")
                name == "com.huawei.wiseplay" -> Unsupported("WisePlay")
                else -> Unsupported(system.trim())
            }
        }

        private fun isClearKey(system: String) = system.trim().lowercase().let { it == "org.w3.clearkey" || it == CLEARKEY }

        /** Without keys, they'd be on a licence server, which isn't supported. */
        private fun clearKey(keys: Map<String, String>): StreamDrm = if (keys.isEmpty()) Unsupported("ClearKey") else ClearKey(keys)

        /** Keys written as `id:key,id:key`, as JSON, or as JSON in a `data:` address. */
        private fun keysIn(licence: String): Map<String, String> {
            val text = licence.trim()
            if (text.startsWith("data:", ignoreCase = true)) {
                val data = text.substringAfter(',', "")
                if (!text.substringBefore(',').endsWith(";base64", ignoreCase = true)) return keysIn(json(data))
                val decoded = runCatching { String(Base64.getDecoder().decode(data)) }.getOrNull() ?: return emptyMap()
                return keysIn(json(decoded))
            }
            return if (text.startsWith("{")) keysIn(json(text)) else pairs(text)
        }

        /** `{"keys":[{"kid":…,"k":…}]}`, or `{"<id>":"<key>"}`. */
        private fun keysIn(json: JsonElement?): Map<String, String> {
            val all = json as? JsonObject ?: return emptyMap()
            val list = all.get("keys")
            if (list == null || !list.isJsonArray) return keys(all.entrySet().map { it.key to it.value.text() })
            return keys(list.asJsonArray.mapNotNull { it as? JsonObject }.map { it.get("kid").text() to it.get("k").text() })
        }

        private fun pairs(text: String) = keys(text.split(',').map { it.substringBefore(':') to it.substringAfter(':', "") })

        /** The pairs that are an id and a key; anything else is left out. */
        private fun keys(pairs: List<Pair<String?, String?>>): Map<String, String> = buildMap {
            for ((id, key) in pairs) put(hex(id) ?: continue, hex(key) ?: continue)
        }

        /** 16 bytes written in hex (with or without a UUID's dashes) or base64, as hex. */
        private fun hex(text: String?): String? {
            val value = text?.trim() ?: return null
            val plain = value.replace("-", "").lowercase()
            if (HEX_128.matches(plain)) return plain
            val bytes = runCatching { Base64.getUrlDecoder().decode(value.replace('+', '-').replace('/', '_')) }.getOrNull()
            return bytes?.takeIf { it.size == 16 }?.joinToString("") { "%02x".format(it) }
        }

        private fun base64Url(hex: String): String =
            Base64.getUrlEncoder().withoutPadding().encodeToString(hex.chunked(2).map { it.toInt(16).toByte() }.toByteArray())

        private fun json(text: String): JsonElement? = runCatching { JsonParser.parseString(text) }.getOrNull()

        private fun JsonElement?.text(): String? = this?.takeIf { it.isJsonPrimitive }?.asString
    }
}
