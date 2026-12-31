package app.tellycine.core

import org.tukaani.xz.MemoryLimitException
import org.tukaani.xz.XZInputStream
import java.io.BufferedInputStream
import java.io.IOException
import java.io.InputStream
import java.util.zip.GZIPInputStream

private const val BUFFER = 64 * 1024
private val GZIP_START = byteArrayOf(0x1f, 0x8b.toByte())
private val XZ_START = byteArrayOf(0xfd.toByte(), '7'.code.toByte(), 'z'.code.toByte(), 'X'.code.toByte(), 'Z'.code.toByte(), 0)

/**
 * The most memory unpacking an XZ file may take, in KB. What it takes is up to whoever made the file:
 * 65 MB with `xz -9`, the most of its usual settings, however small the file is.
 */
private const val XZ_MEMORY_KB = 80 * 1024

/** A file can't be unpacked with the memory there is. */
class TooLittleMemoryException : IOException("There isn't enough memory to unpack it")

/**
 * Unpacks what turns out to be compressed with gzip or XZ, going by how it starts.
 * Many providers serve `.xml.gz` and `.xml.xz` EPGs or gzip playlists without a Content-Encoding header.
 *
 * An XZ file that needs more than [xzMemoryKb], or than there is, throws [TooLittleMemoryException].
 */
fun InputStream.unzipIfNeeded(xzMemoryKb: Int = XZ_MEMORY_KB): InputStream {
    val buffered = if (this is BufferedInputStream) this else BufferedInputStream(this, BUFFER)
    return when {
        buffered.startsWith(GZIP_START) -> BufferedInputStream(GZIPInputStream(buffered, BUFFER), BUFFER)
        // Reading the start is what claims the memory. It's done here as XML parsers disguise the errors they meet there.
        buffered.startsWith(XZ_START) -> BufferedInputStream(XzStream(XZInputStream(buffered, xzMemoryKb)), BUFFER).apply {
            mark(1)
            read()
            reset()
        }
        else -> buffered
    }
}

private fun BufferedInputStream.startsWith(start: ByteArray): Boolean {
    mark(start.size)
    val matches = start.all { read() == it.toInt() and 0xff }
    reset()
    return matches
}

/** Reads [xz], which claims its memory as it's read, so that running out is an error like any other. */
private class XzStream(private val xz: XZInputStream) : InputStream() {
    override fun read(): Int = claiming { xz.read() }
    override fun read(b: ByteArray, off: Int, len: Int): Int = claiming { xz.read(b, off, len) }
    override fun close() = xz.close()

    private inline fun claiming(read: () -> Int): Int = try {
        read()
    } catch (e: MemoryLimitException) {
        throw TooLittleMemoryException()
    } catch (e: OutOfMemoryError) {
        throw TooLittleMemoryException()
    }
}
