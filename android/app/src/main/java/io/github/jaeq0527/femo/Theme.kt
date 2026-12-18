package io.github.jaeq0527.femo

import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.sp

/** Same palette as the Windows app (crates/femo-gui/src/theme.rs). */
@Immutable
data class Palette(
    val dark: Boolean,
    val page: Color,
    val card: Color,
    val cardStroke: Color,
    val field: Color,
    val text: Color,
    val weak: Color,
    val accent: Color,
    val accentHover: Color,
    val accentSoft: Color,
    val warn: Color,
    val danger: Color,
    val ok: Color,
)

val DarkPalette = Palette(
    dark = true,
    page = Color(0xFF15171D), card = Color(0xFF1F222B), cardStroke = Color(0xFF2E3340), field = Color(0xFF121419),
    text = Color(0xFFE6E8EE), weak = Color(0xFF8C92A3),
    accent = Color(0xFF4C8DFF), accentHover = Color(0xFF6EA4FF), accentSoft = Color(0xFF223355),
    warn = Color(0xFFF2B34C), danger = Color(0xFFFF6B6B), ok = Color(0xFF5FD08A),
)

val LightPalette = Palette(
    dark = false,
    page = Color(0xFFE6E3DC), card = Color(0xFFF8F7F3), cardStroke = Color(0xFFD2CEC4), field = Color(0xFFFFFFFF),
    text = Color(0xFF1C1F26), weak = Color(0xFF666B76),
    accent = Color(0xFF2563EB), accentHover = Color(0xFF1D4FC4), accentSoft = Color(0xFFDBE6FF),
    warn = Color(0xFFB46A00), danger = Color(0xFFC62828), ok = Color(0xFF1E8E4E),
)

val LocalPalette = staticCompositionLocalOf { DarkPalette }

/** Headings: Press Start 2P. Everything else: Atkinson Hyperlegible. */
val PixelFont = FontFamily(Font(R.font.press_start_2p))
val BodyFont = FontFamily(Font(R.font.atkinson_regular, FontWeight.Normal), Font(R.font.atkinson_bold, FontWeight.Bold))

object Type {
    val title = TextStyle(fontFamily = PixelFont, fontSize = 28.sp, lineHeight = 34.sp)
    val tagline = TextStyle(fontFamily = PixelFont, fontSize = 9.sp, lineHeight = 14.sp)
    val heading = TextStyle(fontFamily = PixelFont, fontSize = 13.sp, lineHeight = 20.sp)
    val body = TextStyle(fontFamily = BodyFont, fontSize = 16.sp, lineHeight = 22.sp)
    val bold = body.copy(fontWeight = FontWeight.Bold)
    val small = TextStyle(fontFamily = BodyFont, fontSize = 14.sp, lineHeight = 19.sp)
}

@Composable
fun FemoTheme(dark: Boolean, content: @Composable () -> Unit) {
    val p = if (dark) DarkPalette else LightPalette
    val scheme = if (dark) {
        darkColorScheme(
            primary = p.accent, onPrimary = Color.White, background = p.page, onBackground = p.text,
            surface = p.card, onSurface = p.text, onSurfaceVariant = p.weak, outline = p.cardStroke,
            surfaceContainerHigh = p.card, error = p.danger,
        )
    } else {
        lightColorScheme(
            primary = p.accent, onPrimary = Color.White, background = p.page, onBackground = p.text,
            surface = p.card, onSurface = p.text, onSurfaceVariant = p.weak, outline = p.cardStroke,
            surfaceContainerHigh = p.card, error = p.danger,
        )
    }
    androidx.compose.runtime.CompositionLocalProvider(LocalPalette provides p) {
        MaterialTheme(colorScheme = scheme, content = content)
    }
}
