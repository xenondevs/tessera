package xyz.xenondevs.tessera;

import java.lang.foreign.Arena;
import java.util.AbstractList;
import java.util.List;
import java.util.RandomAccess;

/**
 * An immutable list of results in request order. The batch owns its native output buffers
 * independently of the renderer. Wait for all readers to finish before closing it.
 * <p>
 * Use try-with-resources to release the buffers even if writing a file fails.
 * <pre>{@code
 * var requests = List.of(
 *     RenderRequest.item("minecraft:apple", 64).format(RenderRequest.Format.PNG),
 *     RenderRequest.item("minecraft:diamond", 64).format(RenderRequest.Format.PNG)
 * );
 * try (var batch = renderer.render(requests)) {
 *     for (int i = 0; i < batch.size(); i++) {
 *         switch (batch.get(i)) {
 *             case RenderResult.Png png -> png.writeTo(Path.of("icon-" + i + ".png"));
 *             case RenderResult.Failure failure -> System.err.println(failure.error());
 *             case RenderResult.Empty ignored -> { }
 *             case RenderResult.Pixels ignored -> throw new IllegalStateException("Expected PNG");
 *         }
 *     }
 * }
 * }</pre>
 */
public final class RenderBatch extends AbstractList<RenderResult> implements RandomAccess, AutoCloseable {

    private final List<RenderResult> results;
    private final Arena arena;

    RenderBatch(List<RenderResult> results, Arena arena) {
        this.results = results;
        this.arena = arena;
    }

    @Override
    public RenderResult get(int index) {
        return results.get(index);
    }

    @Override
    public int size() {
        return results.size();
    }

    /**
     * Releases all output data, including any views obtained through {@link RenderResult.Output#asByteBuffer()}.
     */
    @Override
    public synchronized void close() {
        if (arena.scope().isAlive())
            arena.close();
    }

}
