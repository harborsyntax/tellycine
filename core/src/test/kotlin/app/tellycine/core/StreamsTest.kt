package app.tellycine.core

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Test
import org.tukaani.xz.LZMA2Options
import org.tukaani.xz.XZOutputStream
import java.io.ByteArrayOutputStream
import java.io.IOException
import java.io.OutputStream
import java.util.zip.GZIPOutputStream

class StreamsTest {
    private val text = "<tv>${"<channel id=\"one\"/>".repeat(20_000)}</tv>"

    private fun packed(with: (OutputStream) -> OutputStream, what: String = text): ByteArray =
        ByteArrayOutputStream().also { out -> with(out).use { it.write(what.toByteArray()) } }.toByteArray()

    private fun xz(what: String = text) = packed({ XZOutputStream(it, LZMA2Options()) }, what)

    private fun unzipped(bytes: ByteArray) = bytes.inputStream().unzipIfNeeded().use { it.readBytes() }.decodeToString()

    @Test
    fun unpacksGzipAndXzAndLeavesTheRest() {
        assertEquals(text, unzipped(packed(::GZIPOutputStream)))
        assertEquals(text, unzipped(xz()))
        assertEquals(text, unzipped(text.toByteArray()))
        assertEquals("", unzipped(xz("")))
        // Several put together, as `cat a.xz b.xz` does.
        assertEquals("onetwo", unzipped(xz("one") + xz("two")))
    }

    @Test
    fun leavesWhatOnlyStartsLikeAPackedFile() {
        for (bytes in listOf(byteArrayOf(), byteArrayOf(0x1f), xz().copyOf(5), "\u00fd7zXZ".toByteArray())) {
            assertArrayEquals(bytes, bytes.inputStream().unzipIfNeeded().readBytes())
        }
    }

    @Test
    fun aCutOffXzFileFailsRatherThanEndingEarly() {
        val whole = xz()
        assertThrows(IOException::class.java) { unzipped(whole.copyOf(whole.size / 2)) }
    }

    @Test
    fun anXzFileThatNeedsTooMuchMemorySaysSo() {
        // What the usual settings make needs 8 MB, whatever the file's size.
        assertThrows(TooLittleMemoryException::class.java) { xz("small").inputStream().unzipIfNeeded(xzMemoryKb = 4 * 1024) }
        assertEquals("small", xz("small").inputStream().unzipIfNeeded(xzMemoryKb = 10 * 1024).readBytes().decodeToString())
    }
}
