package tools.meh.phone

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.encodeToJsonElement
import org.junit.Assert.assertEquals
import org.junit.Test

class PhoneApiTest {
    @Test
    fun readsWhatRustSends() {
        val sent = checkNotNull(javaClass.getResource("/gateway_status.json")).readText()
        val read = Json.decodeFromString<List<GatewayStatus>>(sent)
        assertEquals(Json.parseToJsonElement(sent), Json.encodeToJsonElement(read))
    }
}
