package tools.meh.phone

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.encodeToJsonElement
import org.junit.Assert.assertEquals
import org.junit.Test

class PhoneApiTest {
    private inline fun <reified T> reads(name: String) {
        val sent = checkNotNull(javaClass.getResource("/phone_api/$name.json")).readText()
        val read = Json.decodeFromString<List<T>>(sent)
        assertEquals(Json.parseToJsonElement(sent), Json.encodeToJsonElement(read))
    }

    @Test
    fun readsWhatRustSends() {
        reads<GatewayStatus>("gateway_status")
        reads<PhoneView>("phone_view")
        reads<List<List<ArtifactMenuItem>>>("artifact_menu")
        reads<SearchResults>("search_results")
        reads<DeviceLoad>("device_load")
        reads<ThreadArtifactsSheet>("thread_artifacts")
    }
}
