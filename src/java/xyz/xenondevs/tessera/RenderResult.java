package xyz.xenondevs.tessera;

import org.jspecify.annotations.Nullable;

import java.io.IOException;
import java.lang.foreign.MemorySegment;
import java.nio.ByteBuffer;
import java.nio.file.Files;
import java.nio.file.Path;

import static java.lang.foreign.ValueLayout.JAVA_BYTE;
import static java.nio.file.StandardOpenOption.*;

public sealed interface RenderResult {

    /**
     * Output bytes remain valid until the owning batch or caller-supplied arena closes.
     */
    sealed interface Output extends RenderResult {

        MemorySegment data();

        /**
         * Returns a read-only view of the native bytes without copying.
         */
        default ByteBuffer asByteBuffer() {
            var buffer = data().asByteBuffer();
            return buffer.isReadOnly() ? buffer : buffer.asReadOnlyBuffer();
        }

        /**
         * Copies the output to a Java array that can outlive the batch.
         */
        default byte[] toByteArray() {
            return data().toArray(JAVA_BYTE);
        }

        /**
         * Creates or truncates the file and writes the output bytes unchanged.
         */
        default void writeTo(Path path) throws IOException {
            var buffer = asByteBuffer();
            try (var channel = Files.newByteChannel(path, WRITE, CREATE, TRUNCATE_EXISTING)) {
                while (buffer.hasRemaining())
                    channel.write(buffer);
            }
        }
    }

    sealed interface Static extends Output {

        /**
         * Bounds of the non-transparent pixels, or null if there are none.
         */
        @Nullable Bounds bounds();
    }

    /**
     * An encoded png
     */
    record Png(MemorySegment data, @Nullable Bounds bounds) implements Static {
    }

    /**
     * Raw RGBA pixels (row-major)
     */
    record Pixels(MemorySegment data, int width, int height, @Nullable Bounds bounds) implements Static {
    }

    /**
     * Nothing to draw, e.g. air
     */
    record Empty() implements RenderResult {
    }

    record Failure(Kind kind, String error) implements RenderResult {

        public enum Kind {
            INVALID_REQUEST,
            NO_VARIANT,
            NOT_PRIMED
        }

    }
    
    record Bounds(int minX, int maxX, int minY, int maxY) {
    }
    
}
