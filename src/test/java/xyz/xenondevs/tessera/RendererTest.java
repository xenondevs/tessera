package xyz.xenondevs.tessera;

import javax.imageio.ImageIO;
import java.io.ByteArrayInputStream;
import java.lang.foreign.Arena;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import java.util.concurrent.CompletableFuture;
import java.util.zip.ZipEntry;
import java.util.zip.ZipOutputStream;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

import static java.lang.foreign.ValueLayout.JAVA_BYTE;
import static org.junit.jupiter.api.Assertions.*;

public final class RendererTest {
    private static final Path PACK = Path.of("native/tessera/tests/pack");

    @Test
    void directoryPack() throws Throwable {
        checkPack(new DirectoryPack(PACK.toFile()));
    }

    @Test
    void nioPack() throws Throwable {
        checkPack(new NioPack(PACK));
    }

    @Test
    void zipPack(@TempDir Path temp) throws Throwable {
        var zip = temp.resolve("pack.zip");
        try (var out = new ZipOutputStream(Files.newOutputStream(zip)); var files = Files.walk(PACK)) {
            for (var file : files.filter(Files::isRegularFile).toList()) {
                out.putNextEntry(new ZipEntry(PACK.relativize(file).toString().replace('\\', '/')));
                Files.copy(file, out);
                out.closeEntry();
            }
        }
        checkPack(new ZipPack(zip.toFile(), null));
    }

    private static void checkPack(ResourcePack pack) throws Throwable {
        var item = RenderRequest.item("test:layered", 32, 16);
        var block = RenderRequest.blockState("test:switch", 64);
        RenderResult.Pixels pixels;
        RenderResult.Png png;
        byte[] copy;
        try (var arena = Arena.ofConfined()) {
            var renderer = new TesseraRenderer(List.of(pack));
            try (renderer) {
                assertTrue(renderer.render(List.of(), arena).isEmpty(), "empty batch");
                var results = renderer.render(List.of(
                    item, block.properties("on=invalid"), item.format(RenderRequest.Format.PNG),
                    RenderRequest.model("test:cube", 64), block.properties("on=false")
                ), arena);
                assertTrue(results.size() == 5, "batch size");
                pixels = (RenderResult.Pixels) results.get(0);
                copy = pixels.toByteArray();
                assertTrue(pixels.width() == 32 && pixels.height() == 16 && copy.length == 32 * 16 * 4, "RGBA dimensions");
                assertTrue(results.get(1) instanceof RenderResult.Failure f && f.kind() == RenderResult.Failure.Kind.NO_VARIANT, "variant");
                png = (RenderResult.Png) results.get(2);
                assertTrue(new RenderResult.Bounds(8, 23, 0, 15).equals(pixels.bounds()), "item bounds " + pixels.bounds());
                assertTrue(pixels.bounds().equals(png.bounds()), "PNG bounds");
                var decoded = ImageIO.read(new ByteArrayInputStream(png.toByteArray()));
                assertTrue(decoded.getWidth() == 32 && decoded.getHeight() == 16, "PNG dimensions");
                assertTrue(decoded.getRGB(23, 0) == 0xff007f00, "layer blending");
                var bytes = java.nio.ByteBuffer.wrap(copy);
                for (int y = 0; y < 16; y++)
                    for (int x = 0; x < 32; x++)
                        assertTrue(Integer.rotateRight(bytes.getInt(), 8) == decoded.getRGB(x, y), "PNG pixel mismatch");

                var cube = (RenderResult.Pixels) results.get(3);
                var off = (RenderResult.Pixels) results.get(4);
                assertNotNull(cube.bounds());
                assertEquals(-1L, cube.data().mismatch(off.data()), "block model");
                var mixed = renderer.render(List.of(
                    RenderRequest.item("test:empty", 16), RenderRequest.item("test:missing", 16),
                    RenderRequest.model("test:cube", 0), RenderRequest.item("test:dispatch", 32).nativeResolution(),
                    RenderRequest.item("test:composite", 32, 16)
                ), arena);
                assertTrue(mixed.get(0) instanceof RenderResult.Empty, "empty item");
                assertTrue(mixed.get(1) instanceof RenderResult.Failure f && f.kind() == RenderResult.Failure.Kind.NOT_PRIMED, "unprimed");
                assertTrue(mixed.get(2) instanceof RenderResult.Failure f && f.kind() == RenderResult.Failure.Kind.INVALID_REQUEST, "invalid dimensions");
                var nativeItem = (RenderResult.Pixels) mixed.get(3);
                assertTrue(nativeItem.width() == 2 && nativeItem.height() == 2, "native resolution");
                assertArrayEquals(((RenderResult.Pixels) mixed.get(4)).toByteArray(), copy, "composite after failed requests");
            }
            renderer.close();
            assertArrayEquals(copy, pixels.toByteArray());
            assertTrue(pixels.data().isReadOnly());
            assertTrue(png.data().isReadOnly());
            assertEquals(0x89, Byte.toUnsignedInt(png.data().get(JAVA_BYTE, 0)));
            assertThrows(IllegalStateException.class, () -> renderer.render(List.of(item), arena));
        }
        assertThrows(IllegalStateException.class, () -> pixels.data().get(JAVA_BYTE, 0));
        assertThrows(IllegalStateException.class, () -> png.data().get(JAVA_BYTE, 0));
    }

    @Test
    void batchOutlivesRendererAndWritesOutputs(@TempDir Path temp) throws Throwable {
        var item = RenderRequest.item("test:layered", 32, 16);
        RenderBatch batch;
        try (var renderer = new TesseraRenderer(List.of(new DirectoryPack(PACK.toFile())))) {
            try (var empty = renderer.render(List.of())) {
                assertTrue(empty.isEmpty());
            }
            batch = renderer.render(List.of(item, item.format(RenderRequest.Format.PNG)));
        }

        var path = temp.resolve("output");
        java.nio.ByteBuffer view;
        byte[] copy;
        try (batch) {
            assertEquals(2, batch.size());
            var pixels = assertInstanceOf(RenderResult.Pixels.class, batch.getFirst());
            var png = assertInstanceOf(RenderResult.Png.class, batch.getLast());
            view = pixels.asByteBuffer();
            assertTrue(view.isDirect());
            assertTrue(view.isReadOnly());
            Files.write(path, new byte[4096]);
            for (var result : batch) {
                var image = assertInstanceOf(RenderResult.Static.class, result);
                assertEquals(pixels.bounds(), image.bounds());
                image.writeTo(path);
                assertArrayEquals(image.toByteArray(), Files.readAllBytes(path));
            }
            copy = png.toByteArray();
        }
        assertThrows(IllegalStateException.class, () -> view.get(0));
        assertArrayEquals(copy, Files.readAllBytes(path));
        batch.close();
    }

    @Test
    void batchCanBeReadAndClosedOnAnotherThread() throws Throwable {
        try (var renderer = new TesseraRenderer(List.of(new DirectoryPack(PACK.toFile())));
             var batch = renderer.render(List.of(RenderRequest.item("test:layered", 16)))) {
            var output = assertInstanceOf(RenderResult.Pixels.class, batch.getFirst());
            var expected = output.toByteArray();
            CompletableFuture.runAsync(() -> {
                try (batch) {
                    assertArrayEquals(expected, output.toByteArray());
                }
            }).join();
            assertThrows(IllegalStateException.class, output::toByteArray);
        }
    }

    @Test
    void failedHandoverDoesNotPoisonRenderer() throws Throwable {
        try (var renderer = new TesseraRenderer(List.of(new NioPack(PACK)));
             var shared = Arena.ofShared()) {
            var requests = List.of(RenderRequest.item("test:layered", 16));
            var closed = Arena.ofConfined();
            closed.close();
            assertThrows(IllegalStateException.class, () -> renderer.render(requests, closed));
            try (var confined = Arena.ofConfined()) {
                CompletableFuture.runAsync(() ->
                    assertThrows(WrongThreadException.class, () -> renderer.render(requests, confined))
                ).join();
            }
            var pixels = assertInstanceOf(RenderResult.Pixels.class, renderer.render(requests, shared).getFirst());
            var rgba = pixels.data();
            assertArrayEquals(rgba.toArray(JAVA_BYTE), CompletableFuture.supplyAsync(() -> rgba.toArray(JAVA_BYTE)).join());
        }
    }

    @Test
    void chunkedBatchPreservesOrder() throws Throwable {
        try (var renderer = new TesseraRenderer(List.of(new NioPack(PACK)));
             var arena = Arena.ofConfined()) {
            var requests = new java.util.ArrayList<RenderRequest>();
            for (int i = 0; i < 1031; i++) {
                requests.add(switch (i % 3) {
                    case 0 -> RenderRequest.model("test:cube", 8 + i % 13);
                    case 1 -> RenderRequest.item("test:empty", 16);
                    default -> RenderRequest.model("test:cube", 0);
                });
            }
            var results = renderer.render(requests, arena);
            assertEquals(requests.size(), results.size());
            for (int i = 0; i < results.size(); i++) {
                var result = results.get(i);
                switch (i % 3) {
                    case 0 -> assertEquals(8 + i % 13, assertInstanceOf(RenderResult.Pixels.class, result).width());
                    case 1 -> assertInstanceOf(RenderResult.Empty.class, result);
                    default -> assertEquals(RenderResult.Failure.Kind.INVALID_REQUEST,
                        assertInstanceOf(RenderResult.Failure.class, result).kind());
                }
            }
        }
    }
}
