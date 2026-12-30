package tools.meh.phone

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.size
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp

@Composable
fun SyncNoteLabel(note: SyncNote) {
    val look = LocalLook.current
    Row(horizontalArrangement = Arrangement.spacedBy(5.dp), verticalAlignment = Alignment.CenterVertically) {
        if (note.isUpdating) {
            CircularProgressIndicator(Modifier.size(11.dp), look.quiet, 1.5.dp, trackColor = Color.Transparent)
        }
        Text(note.words, style = Type.besideTitle, color = look.quiet, maxLines = 1)
    }
}
